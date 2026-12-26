//! Cafe / fast-food tables. Idempotent: runs on every start after the main migrations. Shops get the
//! tables too (empty) and a `products.track_stock` column that defaults to 1, so nothing changes for them.
use rusqlite::Connection;

pub fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    let has_track_stock: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('products') WHERE name = 'track_stock')",
        [],
        |r| r.get(0),
    )?;
    if !has_track_stock {
        // 1 = ordinary goods (stock checked and decremented); 0 = a dish sold without stock.
        conn.execute("ALTER TABLE products ADD COLUMN track_stock INTEGER NOT NULL DEFAULT 1", [])?;
    }
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS cafe_menu_items (
            product_id TEXT PRIMARY KEY REFERENCES products(id),
            sort_order INTEGER NOT NULL DEFAULT 0,
            tile_color TEXT NOT NULL DEFAULT '',
            is_visible INTEGER NOT NULL DEFAULT 1,
            send_to_kitchen INTEGER NOT NULL DEFAULT 1
        );

        CREATE TABLE IF NOT EXISTS cafe_orders (
            id TEXT PRIMARY KEY,
            sale_id TEXT NOT NULL UNIQUE REFERENCES sales(id),
            order_no INTEGER NOT NULL,
            order_day TEXT NOT NULL,
            order_type TEXT NOT NULL DEFAULT 'dine_in',
            table_label TEXT NOT NULL DEFAULT '',
            note TEXT NOT NULL DEFAULT '',
            service_charge_uzs INTEGER NOT NULL DEFAULT 0,
            kitchen_status TEXT NOT NULL DEFAULT 'pending',
            kitchen_printed_at TEXT,
            created_at TEXT NOT NULL,
            UNIQUE(order_day, order_no)
        );

        CREATE TABLE IF NOT EXISTS cafe_order_lines (
            id TEXT PRIMARY KEY,
            order_id TEXT NOT NULL REFERENCES cafe_orders(id),
            product_id TEXT NOT NULL,
            name TEXT NOT NULL,
            qty INTEGER NOT NULL,
            note TEXT NOT NULL DEFAULT '',
            to_kitchen INTEGER NOT NULL DEFAULT 1
        );

        CREATE INDEX IF NOT EXISTS idx_cafe_order_lines_order ON cafe_order_lines(order_id);
        CREATE INDEX IF NOT EXISTS idx_cafe_orders_created ON cafe_orders(created_at);",
    )?;
    super::modifiers::migrate_modifiers(conn)?;
    super::recipes::migrate_recipes(conn)?;
    migrate_open_orders(conn)?;
    super::waiter::migrate_waiter_requests(conn)?;
    super::config_sync::migrate_config_sync(conn)?;
    Ok(())
}

/// Phase 2 (T): tables and open (unpaid) table orders, local only (not synced). Also
/// `cafe_order_lines.kitchen_sent_qty`: how much of a paid line had already gone to the kitchen before payment
/// (0 for fast-food, so a reprint prints everything as before).
pub fn migrate_open_orders(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS cafe_tables (
            id TEXT PRIMARY KEY,
            label TEXT NOT NULL,
            zone TEXT NOT NULL DEFAULT '',
            seats INTEGER NOT NULL DEFAULT 4,
            sort_order INTEGER NOT NULL DEFAULT 0,
            is_active INTEGER NOT NULL DEFAULT 1
        );

        CREATE TABLE IF NOT EXISTS cafe_open_orders (
            id TEXT PRIMARY KEY,
            table_id TEXT REFERENCES cafe_tables(id),
            table_label TEXT NOT NULL DEFAULT '',
            order_type TEXT NOT NULL DEFAULT 'dine_in',
            waiter TEXT NOT NULL DEFAULT '',
            guests INTEGER NOT NULL DEFAULT 0,
            note TEXT NOT NULL DEFAULT '',
            opened_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'open'
        );

        CREATE TABLE IF NOT EXISTS cafe_open_order_lines (
            id TEXT PRIMARY KEY,
            order_id TEXT NOT NULL REFERENCES cafe_open_orders(id),
            product_id TEXT NOT NULL,
            sold_as_pack INTEGER NOT NULL DEFAULT 0,
            qty INTEGER NOT NULL,
            note TEXT NOT NULL DEFAULT '',
            kitchen_sent_qty INTEGER NOT NULL DEFAULT 0,
            added_at TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_cafe_open_orders_status ON cafe_open_orders(status, table_id);
        CREATE INDEX IF NOT EXISTS idx_cafe_open_order_lines_order ON cafe_open_order_lines(order_id);",
    )?;
    let has_col = |table: &str, col: &str| -> rusqlite::Result<bool> {
        conn.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM pragma_table_info('{table}') WHERE name = ?1)"),
            [col],
            |r| r.get(0),
        )
    };
    if !has_col("cafe_open_orders", "cancel_reason")? {
        conn.execute("ALTER TABLE cafe_open_orders ADD COLUMN cancel_reason TEXT NOT NULL DEFAULT ''", [])?;
    }
    if !has_col("cafe_order_lines", "kitchen_sent_qty")? {
        conn.execute("ALTER TABLE cafe_order_lines ADD COLUMN kitchen_sent_qty INTEGER NOT NULL DEFAULT 0", [])?;
    }
    Ok(())
}
