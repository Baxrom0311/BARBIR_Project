//! Snapshot bootstrap (desktop side): a brand-new kassa (or the owner's "Serverdan tiklash") imports the shop's
//! current state from `GET /api/v1/restore/snapshot` instead of replaying `sync_log` from seq 0, then continues the
//! normal pull from the snapshot's cursor. This is what makes `SYNC_LOG_RETENTION_DAYS` safe on the server: old log
//! rows are no longer needed to build a kassa.
//!
//! Exactness. The server reads every snapshot page in one REPEATABLE READ snapshot together with `log_seq` (the
//! shop's highest `sync_log.seq` in that snapshot; every log writer holds the per-shop lock, so seqs commit in order).
//! The `stock` section is read FIRST, normally as one page: its rows are exactly the stock after the events with
//! seq <= C (= its `log_seq`). The pull then resumes at C, so every later stock delta is applied once and none twice.
//! All other sections are read afterwards (their pages are at seq >= C) and are idempotent under the replay of
//! events in (C, page seq]: master data is last-writer-wins by `updated_at`, ledger lines / loyalty lines are keyed
//! by their own ids, and a product's stock is never taken from the `products` section (only from `stock`).
use super::remote::{apply_in, store_deferred, RemoteEvent, RemoteOutcome, SETTING_OWN_RECOVERY, SETTING_PULL_CURSOR};
use super::*;
use rusqlite::Connection;
use serde_json::Value;

/// `pending` while a bootstrap is due, `done` after it, `legacy` for a database that predates it (replays the log
/// as before), `unsupported` when the server has no bootstrap sections (old server: legacy replay).
pub const SETTING_SNAPSHOT_BOOTSTRAP: &str = "snapshot_bootstrap";

/// Sections a bootstrap reads after `stock`, in the order they are applied (parents before children: products before
/// variants / prices, customers before their price-list assignment).
pub const BOOTSTRAP_SECTIONS: [&str; 10] = [
    "products",
    "variants",
    "staff",
    "modules",
    "discount_rules",
    "cafe_config",
    "customers",
    "suppliers",
    "price_lists",
    "loyalty",
];

/// Everything a bootstrap downloaded, ready to import in one transaction.
#[derive(Debug, Clone, Default)]
pub struct SnapshotBundle {
    /// `log_seq` of the stock section: the pull continues from here.
    pub cursor: i64,
    /// `stock` section rows (`record` = product | variant).
    pub stock: Vec<Value>,
    /// The other sections as (name, items), in [`BOOTSTRAP_SECTIONS`] order.
    pub sections: Vec<(String, Vec<Value>)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ImportReport {
    pub applied: usize,
    pub skipped: usize,
    pub stock_rows: usize,
    pub warnings: Vec<String>,
}

/// Maps one snapshot item to the pull event type the kassa already knows how to apply (`None` = not an event:
/// a party row, handled by [`ensure_party`]). `record` is dropped from the payload.
fn event_for(section: &str, item: &Value) -> Option<(&'static str, Value)> {
    let record = item.get("record").and_then(Value::as_str).unwrap_or("");
    let ty = match (section, record) {
        ("products", _) => "product_upsert",
        ("variants", _) => "product_variant_upsert",
        ("staff", _) => "staff_upsert",
        ("modules", "business_modules") => "business_modules",
        ("modules", "cafe_features") => "cafe_features",
        ("discount_rules", _) => "discount_rule_upsert",
        ("cafe_config", _) => "cafe_config",
        ("customers", "customer_debt_tx") => "customer_debt_tx",
        ("suppliers", "supplier_tx") => "supplier_tx",
        ("price_lists", "price_list") => "price_list_upsert",
        ("price_lists", "product_price") => "product_price_upsert",
        ("price_lists", "customer_price_list") => "customer_price_list",
        ("loyalty", _) => "loyalty_entry",
        _ => return None,
    };
    let mut payload = item.clone();
    if let Some(obj) = payload.as_object_mut() {
        obj.remove("record");
    }
    Some((ty, payload))
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).map(str::trim).unwrap_or("")
}

/// A customer / supplier row of the snapshot: created (balance 0) when neither its id nor its phone is known. The
/// balance itself is rebuilt from the ledger lines that follow (keyed by line id, so the later pull never books a
/// line twice).
fn ensure_party(conn: &Connection, section: &str, item: &Value) -> DbResult<bool> {
    let (table, name_col, fallback) = match (section, text(item, "record")) {
        ("customers", "customer") => ("customers", "full_name", "Mijoz"),
        ("suppliers", "supplier") => ("suppliers", "name", "Ta'minotchi"),
        _ => return Ok(false),
    };
    let id = text(item, "id");
    if id.is_empty() {
        return Err(DbError::Validation(format!("{section}: party without id")));
    }
    let phone = text(item, "phone");
    let exists: bool = conn.query_row(
        &format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE id = ?1 OR (?2 <> '' AND phone = ?2))"),
        params![id, phone],
        |r| r.get(0),
    )?;
    if exists {
        return Ok(false);
    }
    let name = match text(item, name_col) {
        "" => fallback,
        n => n,
    };
    let now = now_iso();
    let created = match text(item, "created_at") {
        "" => now.as_str(),
        c => c,
    };
    if table == "customers" {
        conn.execute(
            "INSERT INTO customers (id, full_name, phone, debt_uzs, notes, created_at, updated_at)
             VALUES (?1, ?2, ?3, 0, '', ?4, ?4)",
            params![id, name, phone, created],
        )?;
    } else {
        conn.execute(
            "INSERT INTO suppliers (id, name, phone, notes, debt_uzs, deadline_at, created_at, updated_at)
             VALUES (?1, ?2, ?3, '', 0, '', ?4, ?4)",
            params![id, name, phone, created],
        )?;
    }
    Ok(true)
}

impl Database {
    pub fn snapshot_bootstrap_state(&self) -> String {
        self.get_setting(SETTING_SNAPSHOT_BOOTSTRAP).ok().flatten().unwrap_or_default().trim().to_string()
    }

    /// A bootstrap is due (first sync of a young database, or the owner asked for "Serverdan tiklash").
    pub fn snapshot_bootstrap_pending(&self) -> bool {
        self.snapshot_bootstrap_state() == "pending"
    }

    pub fn set_snapshot_bootstrap_state(&self, state: &str) -> DbResult<()> {
        self.set_setting(SETTING_SNAPSHOT_BOOTSTRAP, state)
    }

    /// Start-up check, evaluated once per database. A database that never pulled and holds no products, sales,
    /// intakes or applied remote events is "younger than the server": it bootstraps from the snapshot. Anything else
    /// is marked `legacy` (an existing install keeps its incremental pull exactly as before). Returns true when armed.
    pub fn arm_snapshot_bootstrap_if_young(&self) -> DbResult<bool> {
        if !self.snapshot_bootstrap_state().is_empty() {
            return Ok(false);
        }
        let young = self.pull_cursor() == 0
            && self.with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT NOT EXISTS(SELECT 1 FROM products) AND NOT EXISTS(SELECT 1 FROM sales)
                        AND NOT EXISTS(SELECT 1 FROM stock_intakes) AND NOT EXISTS(SELECT 1 FROM applied_remote_events)",
                    [],
                    |r| r.get::<_, bool>(0),
                )?)
            })?;
        self.set_snapshot_bootstrap_state(if young { "pending" } else { "legacy" })?;
        Ok(young)
    }

    /// The owner's "Serverdan tiklash": rebuild products, stock, staff, customers, ... from the server on the next
    /// sync cycle. Refused while local events still wait to be sent (they would be overwritten by older server state).
    pub fn request_snapshot_restore(&self) -> DbResult<()> {
        if self.pending_outbox_count()? > 0 {
            return Err(DbError::Validation(
                "Avval yuborilmagan hodisalar serverga yetib borsin (internetni tekshiring), keyin qayta urining.".into(),
            ));
        }
        if !self.pull_enabled() {
            return Err(DbError::Validation("Kassa hali do'konga ulanmagan: serverdan tiklab bo'lmaydi.".into()));
        }
        self.set_snapshot_bootstrap_state("pending")
    }

    /// Imports a downloaded snapshot in ONE transaction (all or nothing): applies every section through the same code
    /// as the pull loop, sets the stock from the `stock` section, moves the pull cursor to `bundle.cursor` and marks
    /// the bootstrap done. Refused (nothing changes) while local events wait in the outbox. An item the kassa cannot
    /// use is skipped with a warning, like a malformed pulled event.
    pub fn import_snapshot(&self, bundle: &SnapshotBundle) -> DbResult<ImportReport> {
        let report = self.with_conn(|conn| {
            let mut tx = conn.transaction()?;
            let pending: i64 = tx.query_row("SELECT COUNT(*) FROM sync_outbox WHERE status = 'pending'", [], |r| r.get(0))?;
            if pending > 0 {
                return Err(DbError::Validation("snapshot: local events are not sent yet".into()));
            }
            // The snapshot (seq <= cursor) is the new truth: ids applied before and stock events waiting for a product
            // are either inside it or come again from the pull after the cursor.
            tx.execute("DELETE FROM applied_remote_events", [])?;
            tx.execute("DELETE FROM deferred_remote_events", [])?;
            let mut report = ImportReport::default();
            for (section, items) in &bundle.sections {
                for (i, item) in items.iter().enumerate() {
                    let sp = tx.savepoint()?;
                    let result = match event_for(section, item) {
                        None => ensure_party(&sp, section, item).map(|_| None),
                        Some((ty, payload)) => {
                            let ev = RemoteEvent {
                                seq: 0,
                                event_id: format!("snapshot:{section}:{i}"),
                                device_id: String::new(),
                                event_type: ty.to_string(),
                                entity_id: String::new(),
                                payload,
                                created_at: String::new(),
                            };
                            let mut defers = Vec::new();
                            apply_in(&sp, &ev, false, &mut defers).and_then(|o| {
                                for p in &defers {
                                    store_deferred(&sp, &ev.event_id, "snapshot", ty, "", p)?;
                                }
                                Ok(Some(o))
                            })
                        }
                    };
                    match result {
                        Ok(outcome) => {
                            sp.commit()?;
                            report.applied += 1;
                            if let Some(RemoteOutcome::Applied { warnings, .. }) = outcome {
                                report.warnings.extend(warnings);
                            }
                        }
                        Err(DbError::Validation(m)) => {
                            drop(sp);
                            report.skipped += 1;
                            report.warnings.push(format!("{section}: {m}"));
                        }
                        Err(DbError::Sqlite(rusqlite::Error::SqliteFailure(f, m)))
                            if f.code == rusqlite::ErrorCode::ConstraintViolation =>
                        {
                            drop(sp);
                            report.skipped += 1;
                            report.warnings.push(format!("{section}: constraint {}", m.unwrap_or_default()));
                        }
                        Err(e) => return Err(e),
                    }
                }
            }
            for row in &bundle.stock {
                let id = text(row, "id");
                let Some(qty) = row.get("stock_qty").and_then(Value::as_i64) else { continue };
                if id.is_empty() {
                    continue;
                }
                let table = match text(row, "record") {
                    "variant" => "product_variants",
                    _ => "products",
                };
                report.stock_rows += tx.execute(&format!("UPDATE {table} SET stock_qty = ?1 WHERE id = ?2"), params![qty, id])?;
            }
            tx.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![SETTING_PULL_CURSOR, bundle.cursor.max(0).to_string()],
            )?;
            // The snapshot already holds this kassa's own pushed events: a replay from 0 must never follow.
            for (key, value) in [(SETTING_OWN_RECOVERY, "done"), (SETTING_SNAPSHOT_BOOTSTRAP, "done")] {
                tx.execute(
                    "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![key, value],
                )?;
            }
            tx.commit()?;
            Ok(report)
        })?;
        // Cached modules / discounts / cafe settings are re-read on their next use (their apply bumped the versions).
        Ok(report)
    }
}
