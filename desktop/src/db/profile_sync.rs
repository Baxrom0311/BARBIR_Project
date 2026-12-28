//! Profile sync (docs/SYNC_PROTOCOL.md "Profile sync"): data that used to stay on one kassa now travels as sync
//! events, written in the SAME transaction as the local change and applied on pull:
//!
//! - `customer_upsert` {id, full_name, phone, notes, created_at, updated_at}: a nasiya customer's profile. Never the
//!   debt (that moves only through `customer_debt_tx`).
//! - `supplier_upsert` {id, name, phone, notes, deadline_at, created_at, updated_at}: same for a supplier.
//! - `shop_settings` {settings: {key: value}, updated_at}: the shop-wide keys of [`SHOP_SETTING_KEYS`]. Printer,
//!   paper, copies, kassa number, PINs, tokens and the owner phone (PIN recovery) stay on this kassa.
//! - `quick_products` {groups: [{id, name, position, items: [product id]}], updated_at}: the quick product buttons.
//! - tax codes (`mxik`, `package_code`, `vat_percent`) ride on `product_upsert`.
//!
//! Conflict rule: the newest `updated_at` wins (per key for `shop_settings`). An ABSENT field keeps the local value,
//! so a partial edit never wipes data. An event without `updated_at` (another kassa's one-time seed of what it had
//! before this version) never overwrites: it only creates a missing row or fills an empty field.
use super::{enqueue_outbox, now_iso, DbError, DbResult};
use crate::db::remote::RemoteOutcome;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

/// Shop-wide settings keys that sync, with their max length (same list as the server's `models.ShopSettingKeys`).
pub const SHOP_SETTING_KEYS: &[(&str, usize)] = &[
    ("store_name", 80),
    ("store_phone", 32),
    ("receipt_address", 60),
    ("receipt_tagline", 40),
    ("receipt_footer", 60),
];
/// Local JSON map key -> updated_at that set it (per key last-writer-wins).
const STAMPS_KEY: &str = "shop_settings_stamps";
/// updated_at of the local quick product layout.
const QUICK_STAMP_KEY: &str = "quick_products_updated_at";
/// Set once the data that existed before this version was queued (unstamped) for the cloud.
const SEED_KEY: &str = "profile_sync_seeded";
/// The built-in shop name of a fresh install: counts as "not set" for a seed.
const DEFAULT_STORE_NAME: &str = "Bari Biz!";
const MAX_PARTY_NAME: usize = 80;
const MAX_PARTY_NOTES: usize = 300;
const MAX_QUICK_GROUPS: usize = 12;
const MAX_QUICK_ITEMS: usize = 60;

fn bad(msg: impl Into<String>) -> DbError {
    DbError::Validation(msg.into())
}

fn applied(warnings: Vec<String>) -> RemoteOutcome {
    RemoteOutcome::Applied { catalog_changed: false, warnings }
}

/// Idempotent schema step: the profile stamp of customers / suppliers (their `updated_at` is also bumped by ledger
/// lines, so the profile has its own last-writer-wins stamp).
pub(crate) fn migrate(conn: &Connection) -> DbResult<()> {
    for table in ["customers", "suppliers"] {
        let has: bool = conn.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM pragma_table_info('{table}') WHERE name = 'profile_updated_at')"),
            [],
            |r| r.get(0),
        )?;
        if !has {
            conn.execute(&format!("ALTER TABLE {table} ADD COLUMN profile_updated_at TEXT NOT NULL DEFAULT ''"), [])?;
        }
    }
    Ok(())
}

fn parse_ts(s: &str) -> Option<chrono::DateTime<chrono::FixedOffset>> {
    chrono::DateTime::parse_from_rfc3339(s.trim()).ok()
}

/// True when a remote stamp beats the local one: strictly newer; an unstamped remote never wins; an unstamped local
/// value always loses to a stamped remote one.
pub(crate) fn stamp_wins(remote: &str, local: &str) -> bool {
    let (remote, local) = (remote.trim(), local.trim());
    if remote.is_empty() {
        return false;
    }
    if local.is_empty() {
        return true;
    }
    match (parse_ts(remote), parse_ts(local)) {
        (Some(r), Some(l)) => r > l,
        _ => remote > local,
    }
}

/// A stamp for a local edit: now, but always strictly newer than `prev` (a remote stamp from a clock that runs ahead
/// must never make the next local edit lose).
pub(crate) fn local_stamp(prev: &str) -> String {
    let now = chrono::Utc::now();
    match parse_ts(prev) {
        Some(p) if p.with_timezone(&chrono::Utc) >= now => {
            (p.with_timezone(&chrono::Utc) + chrono::Duration::milliseconds(1)).to_rfc3339()
        }
        _ => now.to_rfc3339(),
    }
}

/// Trims, drops control characters and collapses inner whitespace (same rule as the server).
fn clean_text(s: &str) -> String {
    s.chars()
        .map(|c| if c == '\n' || c == '\t' { ' ' } else { c })
        .filter(|c| !c.is_control())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn opt_str(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(clean_text)
}

// ---- customers / suppliers ---------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Party {
    Customer,
    Supplier,
}

impl Party {
    fn table(self) -> &'static str {
        match self {
            Party::Customer => "customers",
            Party::Supplier => "suppliers",
        }
    }
    fn name_col(self) -> &'static str {
        match self {
            Party::Customer => "full_name",
            Party::Supplier => "name",
        }
    }
    fn event(self) -> &'static str {
        match self {
            Party::Customer => "customer_upsert",
            Party::Supplier => "supplier_upsert",
        }
    }
    fn default_name(self) -> &'static str {
        match self {
            Party::Customer => "Mijoz",
            Party::Supplier => "Ta'minotchi",
        }
    }
}

/// Profile fields of a party edit (which ones a local change touched).
pub(crate) const PARTY_ALL: &[&str] = &["name", "phone", "notes", "deadline_at"];

/// Queues a `customer_upsert` / `supplier_upsert` for a local change, inside the caller's transaction: stamps the
/// row's profile and sends ONLY the listed fields (`name`, `phone`, `notes`, `deadline_at`) with their current
/// values, so a concurrent edit of another field elsewhere is never undone. `created` adds `created_at`.
pub(crate) fn enqueue_party_upsert(conn: &Connection, party: Party, id: &str, fields: &[&str], created: bool) -> DbResult<()> {
    let deadline = if party == Party::Supplier { "deadline_at" } else { "''" };
    let row: Option<(String, String, String, String, String, String)> = conn
        .query_row(
            &format!(
                "SELECT {name}, phone, notes, {deadline}, created_at, profile_updated_at FROM {table} WHERE id = ?1",
                name = party.name_col(),
                table = party.table()
            ),
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
        )
        .optional()?;
    let Some((name, phone, notes, deadline_at, created_at, prev)) = row else { return Ok(()) };
    let stamp = local_stamp(&prev);
    conn.execute(&format!("UPDATE {} SET profile_updated_at = ?1 WHERE id = ?2", party.table()), params![stamp, id])?;
    let mut payload = Map::new();
    payload.insert("id".into(), json!(id));
    for f in fields {
        match *f {
            "name" => {
                payload.insert(party.name_col().into(), json!(name));
            }
            "phone" => {
                payload.insert("phone".into(), json!(phone));
            }
            "notes" => {
                payload.insert("notes".into(), json!(notes));
            }
            "deadline_at" if party == Party::Supplier => {
                payload.insert("deadline_at".into(), json!(deadline_at));
            }
            _ => {}
        }
    }
    if created {
        payload.insert("created_at".into(), json!(created_at));
    }
    payload.insert("updated_at".into(), json!(stamp));
    enqueue_outbox(conn, party.event(), id, &Value::Object(payload))
}

fn valid_deadline(d: &str) -> bool {
    d.is_empty() || chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok()
}

/// Applies a remote `customer_upsert` / `supplier_upsert`. The debt is never touched. A party unknown here is found
/// by id, then by phone (same identity rule as the ledger events), else created with a zero debt.
pub(crate) fn apply_remote_party(conn: &Connection, v: &Value, party: Party) -> DbResult<RemoteOutcome> {
    let id = v.get("id").and_then(Value::as_str).map(str::trim).unwrap_or("");
    if id.is_empty() {
        return Err(bad(format!("{} without id", party.event())));
    }
    let name_key = if party == Party::Customer && v.get("full_name").is_some() { "full_name" } else { "name" };
    let name = opt_str(v, name_key).filter(|s| !s.is_empty()); // a name is never blanked
    let phone = opt_str(v, "phone");
    let notes = opt_str(v, "notes");
    let deadline = if party == Party::Supplier { opt_str(v, "deadline_at") } else { None };
    if name.as_ref().is_some_and(|n| n.chars().count() > MAX_PARTY_NAME)
        || notes.as_ref().is_some_and(|n| n.chars().count() > MAX_PARTY_NOTES)
        || phone.as_ref().is_some_and(|p| p.chars().count() > 32)
    {
        return Err(bad(format!("{}: field too long", party.event())));
    }
    if let Some(d) = &deadline {
        if !valid_deadline(d) {
            return Err(bad(format!("{}: deadline_at must be YYYY-MM-DD", party.event())));
        }
    }
    let stamp = v.get("updated_at").and_then(Value::as_str).map(str::trim).unwrap_or("").to_string();
    let learn_only = stamp.is_empty();
    let (table, name_col) = (party.table(), party.name_col());
    let deadline_col = if party == Party::Supplier { "deadline_at" } else { "''" };

    let mut found: Option<(String, String, String, String, String)> = conn
        .query_row(
            &format!("SELECT id, phone, notes, {deadline_col}, profile_updated_at FROM {table} WHERE id = ?1"),
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?;
    if found.is_none() {
        if let Some(p) = phone.as_deref().filter(|p| !p.is_empty()) {
            found = conn
                .query_row(
                    &format!(
                        "SELECT id, phone, notes, {deadline_col}, profile_updated_at FROM {table} WHERE phone = ?1 ORDER BY created_at, id LIMIT 1"
                    ),
                    params![p],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?;
        }
    }
    let mut warnings = Vec::new();
    let Some((local_id, cur_phone, cur_notes, cur_deadline, local_stamp_v)) = found else {
        let now = now_iso();
        let created = v
            .get("created_at")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| now.clone());
        let n = name.unwrap_or_else(|| party.default_name().to_string());
        if party == Party::Supplier {
            conn.execute(
                "INSERT INTO suppliers (id, name, phone, notes, debt_uzs, deadline_at, created_at, updated_at, profile_updated_at)
                 VALUES (?1, ?2, ?3, ?4, 0, ?5, ?6, ?6, ?7)",
                params![id, n, phone.unwrap_or_default(), notes.unwrap_or_default(), deadline.unwrap_or_default(), created, stamp],
            )?;
        } else {
            conn.execute(
                "INSERT INTO customers (id, full_name, phone, debt_uzs, notes, created_at, updated_at, profile_updated_at)
                 VALUES (?1, ?2, ?3, 0, ?4, ?5, ?5, ?6)",
                params![id, n, phone.unwrap_or_default(), notes.unwrap_or_default(), created, stamp],
            )?;
        }
        return Ok(applied(warnings));
    };
    let (mut name, mut phone, mut notes, mut deadline) = (name, phone, notes, deadline);
    let new_stamp = if learn_only {
        // a seed only fills gaps
        let fill = |cur: &str, v: Option<String>| v.filter(|s| cur.is_empty() && !s.is_empty());
        name = None;
        phone = fill(&cur_phone, phone);
        notes = fill(&cur_notes, notes);
        deadline = fill(&cur_deadline, deadline);
        if phone.is_none() && notes.is_none() && deadline.is_none() {
            return Ok(RemoteOutcome::Ignored);
        }
        local_stamp_v
    } else {
        if !stamp_wins(&stamp, &local_stamp_v) {
            return Ok(RemoteOutcome::Ignored);
        }
        stamp
    };
    // A phone that another local party already uses stays where it is (the kassa refuses duplicates).
    if let Some(p) = phone.as_deref().filter(|p| !p.is_empty()) {
        let taken: Option<String> = conn
            .query_row(&format!("SELECT {name_col} FROM {table} WHERE phone = ?1 AND id != ?2 LIMIT 1"), params![p, local_id], |r| {
                r.get(0)
            })
            .optional()?;
        if let Some(other) = taken {
            warnings.push(format!("Telefon {p} boshqa hamkorda ({other}): mahalliy raqam qoldirildi"));
            phone = None;
        }
    }
    if party == Party::Supplier {
        conn.execute(
            "UPDATE suppliers SET name = COALESCE(?1, name), phone = COALESCE(?2, phone), notes = COALESCE(?3, notes),
                deadline_at = COALESCE(?4, deadline_at), profile_updated_at = ?5 WHERE id = ?6",
            params![name, phone, notes, deadline, new_stamp, local_id],
        )?;
    } else {
        conn.execute(
            "UPDATE customers SET full_name = COALESCE(?1, full_name), phone = COALESCE(?2, phone), notes = COALESCE(?3, notes),
                profile_updated_at = ?4 WHERE id = ?5",
            params![name, phone, notes, new_stamp, local_id],
        )?;
    }
    Ok(applied(warnings))
}

// ---- shop settings -----------------------------------------------------------------------------------------------

fn setting(conn: &Connection, key: &str) -> DbResult<Option<String>> {
    Ok(conn.query_row("SELECT value FROM settings WHERE key = ?1", params![key], |r| r.get(0)).optional()?)
}

fn put_setting(conn: &Connection, key: &str, value: &str) -> DbResult<()> {
    conn.execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

fn stamps(conn: &Connection) -> DbResult<BTreeMap<String, String>> {
    Ok(setting(conn, STAMPS_KEY)?.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default())
}

fn max_len(key: &str) -> Option<usize> {
    SHOP_SETTING_KEYS.iter().find(|(k, _)| *k == key).map(|(_, n)| *n)
}

/// The value a synced key has when it was never stored (so saving the default is not a change).
fn implicit_default(key: &str) -> &'static str {
    match key {
        "receipt_footer" => crate::hardware::receipt_config::DEFAULT_FOOTER,
        _ => "",
    }
}

/// Writes settings inside the caller's transaction. Keys of [`SHOP_SETTING_KEYS`] whose value really changed are
/// stamped and queued as ONE `shop_settings` event; every other key is only written locally.
pub(crate) fn save_settings_tx(conn: &Connection, rows: &[(&str, String)]) -> DbResult<()> {
    let mut changed = Map::new();
    for (k, v) in rows {
        if max_len(k).is_some() {
            let cur = setting(conn, k)?.unwrap_or_else(|| implicit_default(k).to_string());
            if cur != *v {
                changed.insert((*k).to_string(), json!(v));
            }
        }
        put_setting(conn, k, v)?;
    }
    if changed.is_empty() {
        return Ok(());
    }
    let mut st = stamps(conn)?;
    let prev = st.values().fold(String::new(), |acc, s| if stamp_wins(s, &acc) { s.clone() } else { acc });
    let stamp = local_stamp(&prev);
    for k in changed.keys() {
        st.insert(k.clone(), stamp.clone());
    }
    put_setting(conn, STAMPS_KEY, &serde_json::to_string(&st)?)?;
    enqueue_outbox(conn, "shop_settings", "shop", &json!({ "settings": Value::Object(changed), "updated_at": stamp }))
}

impl super::Database {
    /// Saves settings in one transaction; the shop-wide ones are queued for the cloud and the other kassas.
    pub fn save_shop_settings(&self, rows: &[(&str, String)]) -> DbResult<()> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            save_settings_tx(&tx, rows)?;
            tx.commit()?;
            Ok(())
        })
    }

    /// The phone printed on receipts: the shop phone (synced, set on the web) or else the owner's phone.
    pub fn receipt_phone(&self) -> String {
        self.get_setting("store_phone")
            .ok()
            .flatten()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| self.get_setting("owner_phone").ok().flatten())
            .unwrap_or_default()
    }
}

/// Applies a remote `shop_settings` key by key. Unknown keys (device-local ones included) are ignored.
pub(crate) fn apply_remote_settings(conn: &Connection, v: &Value) -> DbResult<RemoteOutcome> {
    let Some(map) = v.get("settings").and_then(Value::as_object) else {
        return Err(bad("shop_settings without settings"));
    };
    let stamp = v.get("updated_at").and_then(Value::as_str).map(str::trim).unwrap_or("").to_string();
    let mut st = stamps(conn)?;
    let mut warnings = Vec::new();
    let mut changed = false;
    for (k, raw) in map {
        let Some(max) = max_len(k) else { continue };
        let Some(val) = raw.as_str().map(clean_text) else {
            warnings.push(format!("Sozlama {k}: noto'g'ri qiymat"));
            continue;
        };
        if val.chars().count() > max || (k == "store_name" && val.is_empty()) {
            warnings.push(format!("Sozlama {k}: qiymat qabul qilinmadi"));
            continue;
        }
        let cur = setting(conn, k)?.unwrap_or_default();
        if stamp.is_empty() {
            let unset = cur.trim().is_empty() || (k == "store_name" && cur.trim() == DEFAULT_STORE_NAME);
            if !unset {
                continue;
            }
        } else if !stamp_wins(&stamp, st.get(k).map(String::as_str).unwrap_or("")) {
            continue;
        } else {
            st.insert(k.clone(), stamp.clone());
        }
        put_setting(conn, k, &val)?;
        changed = true;
    }
    if !changed {
        return Ok(if warnings.is_empty() { RemoteOutcome::Ignored } else { applied(warnings) });
    }
    put_setting(conn, STAMPS_KEY, &serde_json::to_string(&st)?)?;
    Ok(applied(warnings))
}

// ---- quick products ----------------------------------------------------------------------------------------------

fn quick_layout(conn: &Connection) -> DbResult<Vec<Value>> {
    let mut stmt = conn.prepare("SELECT id, name FROM quick_groups ORDER BY position, name COLLATE NOCASE")?;
    let groups = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.collect::<Result<Vec<_>, _>>()?;
    let mut out = Vec::with_capacity(groups.len());
    for (pos, (gid, name)) in groups.into_iter().enumerate() {
        let mut it = conn.prepare("SELECT product_id FROM quick_items WHERE group_id = ?1 ORDER BY position, rowid")?;
        let items = it.query_map(params![gid], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
        out.push(json!({ "id": gid, "name": name, "position": pos, "items": items }));
    }
    Ok(out)
}

/// Queues the whole quick product layout after a local change (inside the caller's transaction).
pub(crate) fn enqueue_quick_products(conn: &Connection) -> DbResult<()> {
    let prev = setting(conn, QUICK_STAMP_KEY)?.unwrap_or_default();
    let stamp = local_stamp(&prev);
    put_setting(conn, QUICK_STAMP_KEY, &stamp)?;
    let groups = quick_layout(conn)?;
    enqueue_outbox(conn, "quick_products", "quick_products", &json!({ "groups": groups, "updated_at": stamp }))
}

/// Applies a remote `quick_products` layout (newest wins, replaces the whole local layout). Products this kassa
/// does not know yet are kept in the layout and show up once they arrive.
pub(crate) fn apply_remote_quick(conn: &Connection, v: &Value) -> DbResult<RemoteOutcome> {
    let Some(groups) = v.get("groups").and_then(Value::as_array) else {
        return Ok(RemoteOutcome::Ignored); // an absent layout keeps the local one
    };
    let stamp = v.get("updated_at").and_then(Value::as_str).map(str::trim).unwrap_or("").to_string();
    if groups.len() > MAX_QUICK_GROUPS {
        return Err(bad("quick_products: too many groups"));
    }
    let mut parsed: Vec<(String, String, i64, Vec<String>)> = Vec::new();
    for g in groups {
        let id = g.get("id").and_then(Value::as_str).map(str::trim).unwrap_or("").to_string();
        let name = g.get("name").and_then(Value::as_str).map(clean_text).unwrap_or_default();
        let n = name.chars().count();
        if id.is_empty() || !(2..=40).contains(&n) || parsed.iter().any(|p| p.0 == id || p.1.eq_ignore_ascii_case(&name)) {
            return Err(bad("quick_products: bad or repeated group"));
        }
        let pos = g.get("position").and_then(Value::as_i64).unwrap_or(parsed.len() as i64);
        let mut items: Vec<String> = Vec::new();
        for it in g.get("items").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]) {
            let pid = it.as_str().map(str::trim).unwrap_or("");
            if pid.is_empty() {
                return Err(bad("quick_products: bad product id"));
            }
            if !items.iter().any(|x| x == pid) {
                items.push(pid.to_string());
            }
        }
        if items.len() > MAX_QUICK_ITEMS {
            return Err(bad("quick_products: too many products in a group"));
        }
        parsed.push((id, name, pos, items));
    }
    let local = setting(conn, QUICK_STAMP_KEY)?.unwrap_or_default();
    if stamp.is_empty() {
        let has: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM quick_groups)", [], |r| r.get(0))?;
        if has {
            return Ok(RemoteOutcome::Ignored);
        }
    } else if !stamp_wins(&stamp, &local) {
        return Ok(RemoteOutcome::Ignored);
    }
    parsed.sort_by_key(|p| p.2);
    conn.execute("DELETE FROM quick_items", [])?;
    conn.execute("DELETE FROM quick_groups", [])?;
    for (gpos, (gid, name, _, items)) in parsed.iter().enumerate() {
        conn.execute("INSERT INTO quick_groups (id, name, position) VALUES (?1, ?2, ?3)", params![gid, name, gpos as i64])?;
        for (ipos, pid) in items.iter().enumerate() {
            conn.execute(
                "INSERT INTO quick_items (group_id, product_id, position) VALUES (?1, ?2, ?3)",
                params![gid, pid, ipos as i64],
            )?;
        }
    }
    if !stamp.is_empty() {
        put_setting(conn, QUICK_STAMP_KEY, &stamp)?;
    }
    Ok(applied(Vec::new()))
}

// ---- product tax -------------------------------------------------------------------------------------------------

/// Adds the product's tax codes to a `product_upsert` payload when it has any (absent = the receiver keeps its own).
pub(crate) fn add_tax_fields(conn: &Connection, wire: &mut Value, product_id: &str) -> DbResult<()> {
    let tax: Option<(String, String, i64)> = conn
        .query_row(
            "SELECT mxik, package_code, vat_percent FROM product_tax WHERE product_id = ?1",
            params![product_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    if let (Some((mxik, package_code, vat)), Some(obj)) = (tax, wire.as_object_mut()) {
        obj.insert("mxik".into(), json!(mxik));
        obj.insert("package_code".into(), json!(package_code));
        obj.insert("vat_percent".into(), json!(vat));
    }
    Ok(())
}

/// Stores the tax codes a remote `product_upsert` carries (only the present, valid ones).
pub(crate) fn apply_remote_tax(conn: &Connection, payload: &Value, product_id: &str, warnings: &mut Vec<String>) -> DbResult<()> {
    let mut mxik: Option<String> = None;
    let mut package_code: Option<String> = None;
    let mut vat: Option<i64> = None;
    if let Some(m) = payload.get("mxik").and_then(Value::as_str).map(str::trim) {
        if m.is_empty() || (m.len() == 17 && m.chars().all(|c| c.is_ascii_digit())) {
            mxik = Some(m.to_string());
        } else {
            warnings.push(format!("MXIK kodi noto'g'ri ({product_id}); mahalliy qiymat qoldirildi"));
        }
    }
    if let Some(p) = payload.get("package_code").and_then(Value::as_str).map(str::trim) {
        if p.len() <= 10 && p.chars().all(|c| c.is_ascii_digit()) {
            package_code = Some(p.to_string());
        } else {
            warnings.push(format!("O'ram kodi noto'g'ri ({product_id}); mahalliy qiymat qoldirildi"));
        }
    }
    if let Some(n) = payload.get("vat_percent").and_then(Value::as_i64) {
        if (0..=100).contains(&n) {
            vat = Some(n);
        } else {
            warnings.push(format!("QQS noto'g'ri ({product_id}); mahalliy qiymat qoldirildi"));
        }
    }
    if mxik.is_none() && package_code.is_none() && vat.is_none() {
        return Ok(());
    }
    conn.execute(
        "INSERT INTO product_tax (product_id, mxik, package_code, vat_percent)
         VALUES (?1, COALESCE(?2, ''), COALESCE(?3, ''), COALESCE(?4, 12))
         ON CONFLICT(product_id) DO UPDATE SET mxik = COALESCE(?2, mxik), package_code = COALESCE(?3, package_code),
             vat_percent = COALESCE(?4, vat_percent)",
        params![product_id, mxik, package_code, vat],
    )?;
    Ok(())
}

// ---- one-time seed -----------------------------------------------------------------------------------------------

/// Queues, once, what this kassa had before profile sync existed: every customer and supplier profile, the shop
/// settings and the quick layout, all WITHOUT `updated_at`, so they only fill gaps in the cloud and on the other
/// kassas and never overwrite a real edit.
pub(crate) fn seed_once(conn: &mut Connection) -> DbResult<()> {
    let tx = conn.transaction()?;
    if setting(&tx, SEED_KEY)?.is_some() {
        return Ok(());
    }
    for party in [Party::Customer, Party::Supplier] {
        let deadline = if party == Party::Supplier { "deadline_at" } else { "''" };
        let rows = {
            let mut stmt = tx.prepare(&format!(
                "SELECT id, {}, phone, notes, {deadline}, created_at FROM {}",
                party.name_col(),
                party.table()
            ))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, String>(5)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            rows
        };
        for (id, name, phone, notes, deadline_at, created_at) in rows {
            let mut p = Map::new();
            p.insert("id".into(), json!(id));
            p.insert(party.name_col().into(), json!(name));
            p.insert("phone".into(), json!(phone));
            p.insert("notes".into(), json!(notes));
            p.insert("created_at".into(), json!(created_at));
            if party == Party::Supplier {
                p.insert("deadline_at".into(), json!(deadline_at));
            }
            enqueue_outbox(&tx, party.event(), &id, &Value::Object(p))?;
        }
    }
    let mut settings = Map::new();
    for (k, _) in SHOP_SETTING_KEYS {
        if let Some(v) = setting(&tx, k)?.map(|v| clean_text(&v)).filter(|v| !v.is_empty()) {
            if *k == "store_name" && v == DEFAULT_STORE_NAME {
                continue;
            }
            settings.insert((*k).to_string(), json!(v));
        }
    }
    if !settings.is_empty() {
        enqueue_outbox(&tx, "shop_settings", "shop", &json!({ "settings": Value::Object(settings) }))?;
    }
    let groups = quick_layout(&tx)?;
    if !groups.is_empty() {
        enqueue_outbox(&tx, "quick_products", "quick_products", &json!({ "groups": groups }))?;
    }
    put_setting(&tx, SEED_KEY, &now_iso())?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
#[path = "profile_sync_tests.rs"]
mod tests;
