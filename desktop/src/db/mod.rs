pub mod analytics;
pub mod cart_audit;
pub mod customers;
pub mod discounts;
pub mod intake;
pub mod product_tax;
pub mod profile_sync;
pub mod products;
pub mod reorder;
pub mod sales;
pub mod shift_report;
pub mod variants;

use chrono::{DateTime, Duration, FixedOffset, TimeZone, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum DbError {
    #[error("Ma'lumotlar bazasi xatosi: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("JSON xatosi: {0}")]
    Serde(#[from] serde_json::Error),
    #[allow(dead_code)]
    #[error("Qulflash xatosi (mutex poisoned)")]
    Lock,
    #[error("Topilmadi: {0}")]
    NotFound(String),
    #[error("Validatsiya xatosi: {0}")]
    Validation(String),
    #[error("Markirovka kodi allaqachon sotilgan: {0}")]
    DuplicateMarking(String),
    #[error("Fayl tizimi xatosi: {0}")]
    Io(#[from] std::io::Error),
}

pub type DbResult<T> = Result<T, DbError>;

mod assistant_log;
mod crash_logs;
mod maintenance;
mod outbox;
pub mod remote;
pub mod snapshot_import;
pub(crate) mod security;
pub mod staff;
pub mod quick;
pub mod supplier_ledger;
pub mod demo_seed;
mod writeoff_list;

pub use security::{constant_time_eq, generate_activation_code, generate_secret};

pub const DEFAULT_SERVER_URL: &str = "https://pos.baribiz.uz";

/// Legacy publicly-known token that older builds seeded on every install. It is rotated on startup.
const LEGACY_DEV_TOKEN: &str = "baribr-dev-token";
/// After this many HTTP rejections an outbox event is parked as `failed` so it can never block the queue.
pub const MAX_OUTBOX_ATTEMPTS: i64 = 8;

/// Process-wide PIN brute-force guard: (consecutive failures, locked-until).

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutboxEvent {
    pub id: String,
    pub event_type: String,
    pub entity_id: String,
    pub payload: serde_json::Value,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrashLogRecord {
    pub id: String,
    pub device_id: String,
    pub store_name: String,
    pub app_version: String,
    pub os_info: String,
    pub level: String,
    pub title: String,
    pub message: String,
    pub stack_trace: String,
    pub context: String,
    pub occurred_at: String,
}

#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
    /// Cached Ombor badge maps (see `analytics::ProductInsights`); per database, shared by its clones.
    insights: analytics::InsightsSlot,
}

impl Database {
    pub fn open<P: AsRef<Path>>(path: P) -> DbResult<Self> {
        let db_path = path.as_ref().to_path_buf();
        if let Some(parent) = db_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }

        let conn = Connection::open(&db_path)?;
        Self::configure_connection(&conn)?;
        conn.execute_batch(include_str!("migrations.sql"))?;
        Self::migrate_product_search(&conn)?;
        // Safe idempotent column migration for existing databases created before deadline_at
        let _ = conn.execute(
            "ALTER TABLE suppliers ADD COLUMN deadline_at TEXT NOT NULL DEFAULT ''",
            [],
        );

        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
            insights: Default::default(),
        };
        db.ensure_default_settings()?;
        let _ = db.sync_owner_staff();
        // Profile sync: queue (once, unstamped) the customers, suppliers, shop settings and quick buttons that existed
        // before this version, so the cloud and the other kassas learn them without anything being overwritten.
        if let Err(e) = db.with_conn(profile_sync::seed_once) {
            tracing::warn!(error = %e, "profil sinxron boshlang'ich navbati yozilmadi");
        }
        let _ = db.ensure_fts5_healthy();
        let _ = db.prune_synced_queues();
        Ok(db)
    }

    #[cfg(test)]
    pub fn open_in_memory() -> DbResult<Self> {
        let conn = Connection::open_in_memory()?;
        Self::configure_connection(&conn)?;
        conn.execute_batch(include_str!("migrations.sql"))?;
        Self::migrate_product_search(&conn)?;
        let db = Self {
            conn: Arc::new(Mutex::new(conn)),
            insights: Default::default(),
        };
        db.ensure_default_settings()?;
        let _ = db.sync_owner_staff();
        // Legacy test fixtures sell marked items without DataMatrix codes; dedicated tests re-enable it.
        db.set_setting("enforce_marking", "false")?;
        Ok(db)
    }

    /// Idempotent upgrade for the product SKU feature: adds `sku` / `is_weighed` to older databases and
    /// rebuilds the FTS5 index so that name + sku + barcode are all searchable.
    fn migrate_product_search(conn: &Connection) -> DbResult<()> {
        // One transaction: a crash half-way (index dropped, triggers gone, rebuild not run) can never leave a
        // database with a missing/stale FTS index.
        let tx = conn.unchecked_transaction()?;
        Self::migrate_product_search_in(&tx)?;
        tx.commit()?;
        crate::cafe::schema::migrate(conn)?;
        // Clothing modules: product variants, seasonal discount rules, exchange links.
        variants::migrate(conn)?;
        crate::wholesale::migrate(conn)?;
        profile_sync::migrate(conn)?;
        Ok(())
    }

    fn migrate_product_search_in(conn: &Connection) -> DbResult<()> {
        let column_names = |table: &str| -> DbResult<Vec<String>> {
            let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
            let cols = stmt
                .query_map([], |r| r.get::<_, String>(1))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(cols)
        };
        let product_cols = column_names("products")?;
        if !product_cols.iter().any(|c| c == "sku") {
            conn.execute("ALTER TABLE products ADD COLUMN sku TEXT NOT NULL DEFAULT ''", [])?;
        }
        if !product_cols.iter().any(|c| c == "is_weighed") {
            conn.execute("ALTER TABLE products ADD COLUMN is_weighed INTEGER NOT NULL DEFAULT 0", [])?;
        }
        // Unit of measure (dona / kg / litr / metr). Weighed goods of older databases were all kg.
        if !product_cols.iter().any(|c| c == "unit") {
            conn.execute("ALTER TABLE products ADD COLUMN unit TEXT NOT NULL DEFAULT 'dona'", [])?;
            conn.execute("UPDATE products SET unit = 'kg' WHERE is_weighed = 1", [])?;
        }
        // Best-before date of an intake batch (optional, `YYYY-MM-DD`) and local-only product form details
        // (kind of pack: blok/quti/pachka, usual supplier). Neither travels as a product field.
        if !column_names("stock_intakes")?.iter().any(|c| c == "expiry_date") {
            conn.execute("ALTER TABLE stock_intakes ADD COLUMN expiry_date TEXT", [])?;
        }
        if !product_cols.iter().any(|c| c == "pack_kind") {
            conn.execute("ALTER TABLE products ADD COLUMN pack_kind TEXT NOT NULL DEFAULT 'Blok'", [])?;
        }
        if !product_cols.iter().any(|c| c == "default_supplier") {
            conn.execute("ALTER TABLE products ADD COLUMN default_supplier TEXT NOT NULL DEFAULT ''", [])?;
        }
        // Order thresholds in base units (0 = not set): "Buyurtma ro'yxati" lists products at or below `min_qty`.
        if !product_cols.iter().any(|c| c == "min_qty") {
            conn.execute("ALTER TABLE products ADD COLUMN min_qty INTEGER NOT NULL DEFAULT 0", [])?;
        }
        if !product_cols.iter().any(|c| c == "max_qty") {
            conn.execute("ALTER TABLE products ADD COLUMN max_qty INTEGER NOT NULL DEFAULT 0", [])?;
        }
        // Weighed sale lines (quantity in grams, prices per kg) are flagged so receipts/lists show kg.
        if !column_names("sale_items")?.iter().any(|c| c == "is_weighed") {
            conn.execute("ALTER TABLE sale_items ADD COLUMN is_weighed INTEGER NOT NULL DEFAULT 0", [])?;
        }
        // The kassa number the receipt was issued under (0 = old row, fall back to the current setting).
        if !column_names("sales")?.iter().any(|c| c == "kassa_no") {
            conn.execute("ALTER TABLE sales ADD COLUMN kassa_no INTEGER NOT NULL DEFAULT 0", [])?;
        }
        // Split payment: how each receipt settled (cash / card / nasiya). Old rows are backfilled once from the
        // single payment_method so every report can sum these columns.
        if !column_names("sales")?.iter().any(|c| c == "cash_uzs") {
            conn.execute_batch(
                "ALTER TABLE sales ADD COLUMN cash_uzs INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE sales ADD COLUMN card_uzs INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE sales ADD COLUMN debt_uzs INTEGER NOT NULL DEFAULT 0;
                 UPDATE sales SET cash_uzs = total_uzs WHERE payment_method = 'cash';
                 UPDATE sales SET card_uzs = total_uzs WHERE payment_method = 'card';
                 UPDATE sales SET debt_uzs = total_uzs WHERE payment_method = 'debt';",
            )?;
        }
        // Per-cashier shifts: who owns the shift, how it was closed and whether the owner took the cash over.
        if !column_names("shifts")?.iter().any(|c| c == "staff_id") {
            conn.execute_batch(
                "ALTER TABLE shifts ADD COLUMN staff_id TEXT NOT NULL DEFAULT '';
                 ALTER TABLE shifts ADD COLUMN closed_by TEXT NOT NULL DEFAULT '';
                 ALTER TABLE shifts ADD COLUMN close_kind TEXT NOT NULL DEFAULT 'normal';
                 ALTER TABLE shifts ADD COLUMN counted INTEGER NOT NULL DEFAULT 1;
                 ALTER TABLE shifts ADD COLUMN handover_status TEXT NOT NULL DEFAULT 'none';
                 ALTER TABLE shifts ADD COLUMN handover_cash INTEGER;
                 ALTER TABLE shifts ADD COLUMN handover_at TEXT;
                 ALTER TABLE shifts ADD COLUMN handover_by TEXT NOT NULL DEFAULT '';",
            )?;
        }
        // Staff phone and the biggest discount a person may give at the till (percent of the receipt).
        // Existing people keep today's behaviour (no limit); new cashiers start at 5%.
        {
            let staff_cols = column_names("staff")?;
            if !staff_cols.iter().any(|c| c == "phone") {
                conn.execute("ALTER TABLE staff ADD COLUMN phone TEXT NOT NULL DEFAULT ''", [])?;
            }
            if !staff_cols.iter().any(|c| c == "max_discount_pct") {
                conn.execute("ALTER TABLE staff ADD COLUMN max_discount_pct INTEGER NOT NULL DEFAULT 100", [])?;
            }
        }
        if !column_names("shifts")?.iter().any(|c| c == "cash_diff_reason") {
            conn.execute("ALTER TABLE shifts ADD COLUMN cash_diff_reason TEXT NOT NULL DEFAULT ''", [])?;
        }
        // What the owner expected in the drawer when the shift was opened and why the cashier's count differed
        // (the K8 note promises a reason on a difference). Local only: they are not part of the synced shift.
        if !column_names("shifts")?.iter().any(|c| c == "opening_expected") {
            conn.execute_batch(
                "ALTER TABLE shifts ADD COLUMN opening_expected INTEGER;
                 ALTER TABLE shifts ADD COLUMN open_note TEXT NOT NULL DEFAULT '';",
            )?;
        }
        // Which kassa ran the shift: the list in Ombor -> Smenalar shows it and filters by it. Rows from before
        // the column belong to the kassa this database is (that is the only kassa that could have opened them).
        if !column_names("shifts")?.iter().any(|c| c == "kassa_no") {
            conn.execute("ALTER TABLE shifts ADD COLUMN kassa_no INTEGER NOT NULL DEFAULT 0", [])?;
            let kassa = crate::db::remote::kassa_no_conn(conn);
            conn.execute("UPDATE shifts SET kassa_no = ?1 WHERE kassa_no = 0", [kassa])?;
        }
        // Who (the owner) approved a refund. Empty for sales and for refunds made before the column.
        if !column_names("sales")?.iter().any(|c| c == "approved_by") {
            conn.execute("ALTER TABLE sales ADD COLUMN approved_by TEXT NOT NULL DEFAULT ''", [])?;
        }
        // Block price printed on the shelf tag (local only; -1 = tag printed before it was remembered).
        if !column_names("tag_prints")?.iter().any(|c| c == "pack_price_uzs") {
            conn.execute("ALTER TABLE tag_prints ADD COLUMN pack_price_uzs INTEGER NOT NULL DEFAULT -1", [])?;
        }
        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_products_sku ON products(sku COLLATE NOCASE)",
            [],
        )?;
        let fts_has_sku = column_names("products_fts")?.iter().any(|c| c == "sku");
        if !fts_has_sku {
            conn.execute_batch(
                "DROP TRIGGER IF EXISTS products_ai;
                 DROP TRIGGER IF EXISTS products_ad;
                 DROP TRIGGER IF EXISTS products_au;
                 DROP TABLE IF EXISTS products_fts;",
            )?;
        }
        conn.execute_batch(include_str!("fts.sql"))?;
        if !fts_has_sku {
            conn.execute("INSERT INTO products_fts(products_fts) VALUES('rebuild')", [])?;
        }
        Ok(())
    }

    fn configure_connection(conn: &Connection) -> DbResult<()> {
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = FULL;
            PRAGMA foreign_keys = ON;
            PRAGMA busy_timeout = 5000;
            PRAGMA journal_size_limit = 16777216;
            PRAGMA auto_vacuum = INCREMENTAL;
            PRAGMA temp_store = MEMORY;
            PRAGMA cache_size = -16000;
            PRAGMA mmap_size = 67108864;
            ",
        )?;
        Ok(())
    }

    pub fn with_conn<F, T>(&self, f: F) -> DbResult<T>
    where
        F: FnOnce(&mut Connection) -> DbResult<T>,
    {
        // A thread that panicked while holding the connection must not brick every later call: take the guard
        // back from the poisoned lock. An open transaction is rolled back by its Drop while unwinding; the
        // explicit ROLLBACK below only covers a hand-written BEGIN that was left open.
        let mut guard = match self.conn.lock() {
            Ok(g) => g,
            Err(poisoned) => {
                let mut g = poisoned.into_inner();
                if !g.is_autocommit() {
                    let _ = g.execute_batch("ROLLBACK");
                }
                g
            }
        };
        f(&mut guard)
    }

    fn ensure_default_settings(&self) -> DbResult<()> {
        let defaults = [
            ("device_id", Uuid::now_v7().to_string()),
            ("store_name", "Bari Biz!".to_string()),
            ("owner_name", "Do'kon egasi".to_string()),
            ("owner_phone", "".to_string()),
            // Per-install activation code (8 digits). It is written to `activation_code.txt` in the data
            // folder until the shop is activated; there is no shared built-in password.
            ("shop_password", generate_activation_code()),
            ("auth_logged_in", "false".to_string()),
            // No default PIN: the owner must create one on first launch (login stage 1).
            ("ombor_pin", String::new()),
            ("sync_url", DEFAULT_SERVER_URL.to_string()),
            // Unique per-install secret (never a shared default)
            ("sync_token", generate_secret()),
            ("printer_name", "XP-80C".to_string()),
            ("enforce_marking", "true".to_string()),
            ("dark_mode", "false".to_string()),
            // Scale-label barcodes (EAN-13 starting with 2): off until the owner turns them on in Sozlamalar.
            ("scale_barcodes", "false".to_string()),
        ];

        self.with_conn(|conn| {
            for (k, v) in &defaults {
                conn.execute(
                    "INSERT OR IGNORE INTO settings (key, value) VALUES (?1, ?2)",
                    params![k, v],
                )?;
            }
            let legacy_pass: String = conn
                .query_row("SELECT value FROM settings WHERE key = 'shop_password'", [], |r| r.get(0))
                .unwrap_or_default();
            if legacy_pass.trim().is_empty() || legacy_pass.trim() == "baribiz2026" {
                conn.execute(
                    "UPDATE settings SET value = ?1 WHERE key = 'shop_password'",
                    params![generate_activation_code()],
                )?;
            }
            // Rotate the legacy shared token / empty token left behind by older builds.
            let current: String = conn
                .query_row("SELECT value FROM settings WHERE key = 'sync_token'", [], |r| r.get(0))
                .unwrap_or_default();
            if current.trim().is_empty() || current.trim() == LEGACY_DEV_TOKEN {
                conn.execute(
                    "UPDATE settings SET value = ?1 WHERE key = 'sync_token'",
                    params![generate_secret()],
                )?;
            }
            security::migrate_plaintext_pin(conn)?;
            Ok(())
        })
    }

    pub fn get_setting(&self, key: &str) -> DbResult<Option<String>> {
        self.with_conn(|conn| {
            let val = conn
                .query_row(
                    "SELECT value FROM settings WHERE key = ?1",
                    params![key],
                    |row| row.get(0),
                )
                .optional()?;
            Ok(val)
        })
    }

    /// True when the owner enabled scale-label barcodes (default OFF).
    pub fn scale_barcodes_enabled(&self) -> bool {
        self.get_setting("scale_barcodes").ok().flatten().is_some_and(|v| v.trim() == "true")
    }

    pub fn set_setting(&self, key: &str, value: &str) -> DbResult<()> {
        self.with_conn(|conn| {
            conn.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )?;
            Ok(())
        })
    }

}

pub fn new_id() -> String {
    Uuid::now_v7().to_string()
}

pub fn now_iso() -> String {
    Utc::now().to_rfc3339()
}

/// Returns Uzbekistan standard timezone (`Asia/Tashkent`, UTC+5).
pub fn tashkent_offset() -> FixedOffset {
    FixedOffset::east_opt(5 * 3600).unwrap_or_else(|| *Utc::now().fixed_offset().offset())
}

/// Returns `(start_utc_rfc3339, end_utc_rfc3339)` covering the full local Tashkent day
/// `days_ago` days before today, plus its `DD.MM` display label.
pub fn tashkent_day_utc_bounds(days_ago: i64) -> (String, String, String) {
    let tz = tashkent_offset();
    let local_day = Utc::now().with_timezone(&tz).date_naive() - Duration::days(days_ago);
    let label = local_day.format("%d.%m").to_string();
    let start_utc = local_day
        .and_hms_opt(0, 0, 0)
        .and_then(|naive| tz.from_local_datetime(&naive).single())
        .map(|dt| dt.with_timezone(&Utc))
        .unwrap_or_else(|| Utc::now() - Duration::days(days_ago));
    let end_utc = start_utc + Duration::days(1);
    (start_utc.to_rfc3339(), end_utc.to_rfc3339(), label)
}

/// Formats an RFC3339 UTC timestamp string into Uzbekistan local time (`UTC+5`).
pub fn format_tashkent_time(iso: &str, short: bool) -> String {
    if let Ok(dt) = DateTime::parse_from_rfc3339(iso) {
        let local = dt.with_timezone(&tashkent_offset());
        return if short {
            local.format("%Y-%m-%d %H:%M").to_string()
        } else {
            local.format("%Y-%m-%d %H:%M:%S").to_string()
        };
    }
    let clean = iso.replace('T', " ");
    clean.chars().take(if short { 16 } else { 19 }).collect()
}

pub fn enqueue_outbox(
    tx: &rusqlite::Connection,
    event_type: &str,
    entity_id: &str,
    payload: &impl Serialize,
) -> DbResult<()> {
    enqueue_outbox_as(tx, &new_id(), event_type, entity_id, payload).map(|_| ())
}

/// Same as [`enqueue_outbox`] but under a caller-chosen event id (phone events keep the phone's own id so
/// the cloud and every kassa see ONE event). Returns `false` when that id is already in the outbox
/// (already published): the insert is skipped instead of failing the surrounding transaction.
pub fn enqueue_outbox_as(
    tx: &rusqlite::Connection,
    outbox_id: &str,
    event_type: &str,
    entity_id: &str,
    payload: &impl Serialize,
) -> DbResult<bool> {
    let json = serde_json::to_string(payload)?;
    let now = now_iso();
    let n = tx.execute(
        "INSERT OR IGNORE INTO sync_outbox (id, event_type, entity_id, payload, status, created_at)
         VALUES (?1, ?2, ?3, ?4, 'pending', ?5)",
        params![outbox_id, event_type, entity_id, json, now],
    )?;
    Ok(n > 0)
}

/// Formats integer UZS amounts with spaces as thousands separators (e.g. `82000` -> `"82 000"`).
pub fn format_uzs(amount: i64) -> String {
    let neg = amount < 0;
    let digits = amount.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    if neg {
        out.push('-');
    }
    let len = digits.len();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push(' ');
        }
        out.push(ch);
    }
    out
}

/// Formats stock quantity as `"6 blok + 2 dona"` or `"10 blok"` or `"5 dona"`.
pub fn format_stock_packs(stock_qty: i64, pack_qty: i64) -> String {
    let pq = pack_qty.max(1);
    if pq == 1 || stock_qty <= 0 {
        return format!("{stock_qty} dona");
    }
    let packs = stock_qty / pq;
    let rem = stock_qty % pq;
    match (packs, rem) {
        (0, r) => format!("{r} dona"),
        (p, 0) => format!("{p} blok"),
        (p, r) => format!("{p} blok + {r} dona"),
    }
}

/// Ombor text of a stock below zero (a sale the owner approved): `Minus: -3 dona`; `None` when stock is not negative.
pub fn negative_stock_text(stock_qty: i64) -> Option<String> {
    (stock_qty < 0).then(|| format!("Minus: {stock_qty} dona"))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod sku_tests;

#[cfg(test)]
mod weighed_tests;
#[cfg(test)]
mod unit_tests;
#[cfg(test)]
mod split_payment_tests;
#[cfg(test)]
mod staff_tests;
#[cfg(test)]
mod shift_report_tests;
#[cfg(test)]
mod quick_tests;

#[cfg(test)]
mod stock_rules_tests;
#[cfg(test)]
mod kirim_tests;
#[cfg(test)]
mod attention_tests;
#[cfg(test)]
mod supplier_ledger_tests;
#[cfg(test)]
mod analytics_tests;
#[cfg(test)]
mod clothing_tests;

#[cfg(test)]
mod poison_tests {
    use super::*;

    #[test]
    fn a_panic_inside_with_conn_does_not_brick_the_database() {
        let db = Database::open_in_memory().expect("memory db");
        let db2 = db.clone();
        let joined = std::thread::spawn(move || {
            let _ = db2.with_conn(|_c| -> DbResult<()> { panic!("boom while holding the connection") });
        })
        .join();
        assert!(joined.is_err(), "the worker thread panicked");
        assert!(db.conn.is_poisoned(), "the lock is poisoned now");
        assert!(db.get_setting("store_name").is_ok(), "later calls still work");
        assert!(db.with_conn(|c| Ok(c.is_autocommit())).expect("with_conn"));
    }

    #[test]
    fn a_transaction_left_open_by_a_panic_is_rolled_back() {
        let db = Database::open_in_memory().expect("memory db");
        let db2 = db.clone();
        let _ = std::thread::spawn(move || {
            let _ = db2.with_conn(|c| -> DbResult<()> {
                c.execute_batch("BEGIN")?;
                panic!("boom inside a transaction");
            });
        })
        .join();
        assert!(db.with_conn(|c| Ok(c.is_autocommit())).expect("with_conn"));
    }
}
