//! Menu tiles of the cafe kassa screen and the per-product cafe switches (menu row, kitchen, stockless dish).
use crate::db::{enqueue_outbox, now_iso, Database, DbError, DbResult};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CafeMenuTile {
    pub product_id: String,
    pub name: String,
    pub category: String,
    pub sale_price: i64,
    /// '' = category colour.
    pub tile_color: String,
    pub sort_order: i64,
    pub send_to_kitchen: bool,
    pub track_stock: bool,
    pub stock_qty: i64,
}

/// Menu settings of one product (row of `cafe_menu_items`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CafeMenuItemInput {
    pub product_id: String,
    pub sort_order: i64,
    /// '' (category colour) or `#RRGGBB`.
    pub tile_color: String,
    pub is_visible: bool,
    pub send_to_kitchen: bool,
}

impl Default for CafeMenuItemInput {
    fn default() -> Self {
        Self { product_id: String::new(), sort_order: 0, tile_color: String::new(), is_visible: true, send_to_kitchen: true }
    }
}

pub(crate) fn valid_color(c: &str) -> bool {
    c.is_empty() || (c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|ch| ch.is_ascii_hexdigit()))
}

/// True unless the product is a stockless dish (`track_stock = 0`). Unknown products count as tracked.
pub(crate) fn tracks_stock(conn: &Connection, product_id: &str) -> rusqlite::Result<bool> {
    let v: Option<i64> = conn
        .query_row("SELECT track_stock FROM products WHERE id = ?1", params![product_id], |r| r.get(0))
        .optional()?;
    Ok(v.map_or(true, |t| t != 0))
}

/// THE stock rule of sales (checkout, refund fallback, pulled sales, recipes): true when the stored features are a
/// fast-food / cafe with "Qoldiqsiz taomlar" (`sell_without_stock`) on. Reads the `cafe_features` settings row
/// directly (we are usually inside a transaction holding the connection): call it ONCE per transaction and pass
/// the result to [`stockless_with`]. A missing / broken document, or an unknown business type, means "shop": false.
/// Same rule as the kassa screen's `callbacks::cafe::stockless`.
pub(crate) fn cafe_stockless_enabled(conn: &Connection) -> bool {
    conn.query_row(
        "SELECT value FROM settings WHERE key = ?1",
        params![super::features::KEY_CAFE_FEATURES],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .ok()
    .flatten()
    .and_then(|raw| serde_json::from_str::<super::CafeFeatures>(&raw).ok())
    .map_or(false, |f| matches!(f.business_type.as_str(), "fastfood" | "cafe") && f.sell_without_stock)
}

/// A sale of `product_id` moves no stock: the stockless rule is on (`cafe_stockless_enabled`, pre-loaded once per
/// transaction) AND the product is a stockless dish (`track_stock = 0`). Unknown products count as tracked.
/// In a shop (or with the module off) every product moves stock, whatever its `track_stock`.
pub(crate) fn stockless_with(conn: &Connection, product_id: &str, cafe_stockless_enabled: bool) -> rusqlite::Result<bool> {
    if !cafe_stockless_enabled {
        return Ok(false);
    }
    Ok(!tracks_stock(conn, product_id)?)
}

/// [`stockless_with`] reading the features itself (one-off callers; a checkout reads them once instead).
pub(crate) fn stockless_tx(conn: &Connection, product_id: &str) -> rusqlite::Result<bool> {
    stockless_with(conn, product_id, cafe_stockless_enabled(conn))
}

/// Pulled `product_upsert`: stores `track_stock` when the payload carries it as a bool (absent = keep the local value).
pub(crate) fn apply_remote_track_stock(conn: &Connection, payload: &serde_json::Value, product_id: &str) -> rusqlite::Result<()> {
    if let Some(track) = payload.get("track_stock").and_then(serde_json::Value::as_bool) {
        conn.execute("UPDATE products SET track_stock = ?1 WHERE id = ?2", params![i64::from(track), product_id])?;
    }
    Ok(())
}

impl Database {
    /// Active products as menu tiles, by category, then `sort_order`, then name. Products without a
    /// `cafe_menu_items` row are shown with defaults; `is_visible = 0` hides a product from the menu.
    pub fn cafe_menu(&self) -> DbResult<Vec<CafeMenuTile>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT p.id, p.name, p.category, p.sale_price,
                        COALESCE(m.tile_color, ''), COALESCE(m.sort_order, 0), COALESCE(m.send_to_kitchen, 1),
                        p.track_stock, p.stock_qty
                 FROM products p
                 LEFT JOIN cafe_menu_items m ON m.product_id = p.id
                 WHERE p.is_active = 1 AND COALESCE(m.is_visible, 1) = 1
                 ORDER BY p.category COLLATE NOCASE, COALESCE(m.sort_order, 0), p.name COLLATE NOCASE",
            )?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(CafeMenuTile {
                        product_id: r.get(0)?,
                        name: r.get(1)?,
                        category: r.get(2)?,
                        sale_price: r.get(3)?,
                        tile_color: r.get(4)?,
                        sort_order: r.get(5)?,
                        send_to_kitchen: r.get::<_, i64>(6)? != 0,
                        track_stock: r.get::<_, i64>(7)? != 0,
                        stock_qty: r.get(8)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Stores the menu row of a product and queues a `cafe_config` (`menu_item`) event in the same transaction.
    pub fn cafe_menu_upsert(&self, item: &CafeMenuItemInput) -> DbResult<()> {
        let color = item.tile_color.trim();
        if !valid_color(color) {
            return Err(DbError::Validation("Plitka rangi #RRGGBB ko'rinishida bo'lishi kerak".into()));
        }
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM products WHERE id = ?1)",
                params![item.product_id],
                |r| r.get(0),
            )?;
            if !exists {
                return Err(DbError::NotFound(format!("Tovar topilmadi: {}", item.product_id)));
            }
            tx.execute(
                "INSERT INTO cafe_menu_items (product_id, sort_order, tile_color, is_visible, send_to_kitchen)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(product_id) DO UPDATE SET
                    sort_order = excluded.sort_order,
                    tile_color = excluded.tile_color,
                    is_visible = excluded.is_visible,
                    send_to_kitchen = excluded.send_to_kitchen",
                params![
                    item.product_id,
                    item.sort_order,
                    color,
                    i64::from(item.is_visible),
                    i64::from(item.send_to_kitchen)
                ],
            )?;
            super::config_sync::enqueue_current_tx(&tx, super::config_sync::KIND_MENU_ITEM, &item.product_id)?;
            tx.commit()?;
            Ok(())
        })
    }

    /// `false` = a dish sold without stock (no check, no decrement). Queues a `product_upsert` carrying
    /// `track_stock` in the same transaction so the cloud stops decrementing it too.
    /// `true` is refused while the dish has a texnik karta (its ingredients are deducted per portion, so tracking
    /// the dish's own stock too would lose stock twice) or kombo slots (its stock lives in its components).
    pub fn set_track_stock(&self, product_id: &str, track: bool) -> DbResult<()> {
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            set_track_stock_tx(&tx, product_id, track, &now)?;
            tx.commit()?;
            Ok(())
        })
    }
}

/// [`Database::set_track_stock`] inside the caller's transaction (the combo editor flips it together with the slots).
pub(crate) fn set_track_stock_tx(tx: &Connection, product_id: &str, track: bool, now: &str) -> DbResult<()> {
    if track {
        let has_recipe: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM cafe_recipes WHERE product_id = ?1)",
            params![product_id],
            |r| r.get(0),
        )?;
        if has_recipe {
            return Err(DbError::Validation(
                "Texnik kartasi bor taom qoldiqli bo'la olmaydi: qoldig'i xomashyodan ayiriladi. Avval texnik kartani o'chiring".into(),
            ));
        }
        let is_combo: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM cafe_combo_slots WHERE combo_id = ?1)",
            params![product_id],
            |r| r.get(0),
        )?;
        if is_combo {
            return Err(DbError::Validation(
                "Kombo qoldiqli bo'la olmaydi: qoldig'i tarkibidagi taomlardan ayiriladi. Avval kombo tarkibini o'chiring".into(),
            ));
        }
    }
    let n = tx.execute(
        "UPDATE products SET track_stock = ?1, updated_at = ?2 WHERE id = ?3",
        params![i64::from(track), now, product_id],
    )?;
    if n == 0 {
        return Err(DbError::NotFound(format!("Tovar topilmadi: {product_id}")));
    }
    let product = tx
        .query_row(
            &format!(
                "SELECT {} FROM products WHERE id = ?1",
                crate::db::products::PRODUCT_SELECT_COLS
            ),
            params![product_id],
            crate::db::products::map_product_row,
        )
        .optional()?
        .ok_or_else(|| DbError::NotFound(format!("Tovar topilmadi: {product_id}")))?;
    // Same wire shape as products::enqueue_product_upsert (stock never travels) + `track_stock`.
    let mut wire = serde_json::to_value(&product)?;
    if let Some(obj) = wire.as_object_mut() {
        obj.insert("stock_qty".into(), serde_json::Value::from(0));
        obj.insert("track_stock".into(), serde_json::Value::from(track));
    }
    crate::db::profile_sync::add_tax_fields(tx, &mut wire, product_id)?;
    enqueue_outbox(tx, "product_upsert", product_id, &wire)?;
    Ok(())
}

// ---- menu management (Ombor product form + "Menyu tartibi") ----

impl Database {
    /// The stored `cafe_menu_items` row of a product (`None` = never configured: the menu uses the defaults).
    pub fn cafe_menu_item(&self, product_id: &str) -> DbResult<Option<CafeMenuItemInput>> {
        self.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT product_id, sort_order, tile_color, is_visible, send_to_kitchen
                     FROM cafe_menu_items WHERE product_id = ?1",
                    params![product_id],
                    |r| {
                        Ok(CafeMenuItemInput {
                            product_id: r.get(0)?,
                            sort_order: r.get(1)?,
                            tile_color: r.get(2)?,
                            is_visible: r.get::<_, i64>(3)? != 0,
                            send_to_kitchen: r.get::<_, i64>(4)? != 0,
                        })
                    },
                )
                .optional()?;
            Ok(row)
        })
    }

    /// `products.track_stock` of one product (unknown products count as tracked).
    pub fn product_tracks_stock(&self, product_id: &str) -> DbResult<bool> {
        self.with_conn(|conn| Ok(tracks_stock(conn, product_id)?))
    }

    /// Ids of the active stockless dishes (`track_stock = 0`). Empty for shops.
    pub fn stockless_product_ids(&self) -> DbResult<std::collections::HashSet<String>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare("SELECT id FROM products WHERE is_active = 1 AND track_stock = 0")?;
            let ids = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<Result<std::collections::HashSet<_>, _>>()?;
            Ok(ids)
        })
    }

    /// Moves a visible menu tile one place up (`up`) or down inside its category and renumbers that category's
    /// visible tiles 0, 10, 20... (other columns of existing rows are kept; missing rows get the defaults).
    /// `Ok(false)` when the tile is already first/last or not in the menu.
    pub fn cafe_menu_move(&self, product_id: &str, up: bool) -> DbResult<bool> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let category: Option<String> = tx
                .query_row(
                    "SELECT category FROM products WHERE id = ?1 AND is_active = 1",
                    params![product_id],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(category) = category else { return Ok(false) };
            let mut ids: Vec<String> = {
                let mut stmt = tx.prepare(
                    "SELECT p.id FROM products p
                     LEFT JOIN cafe_menu_items m ON m.product_id = p.id
                     WHERE p.is_active = 1 AND COALESCE(m.is_visible, 1) = 1 AND p.category = ?1
                     ORDER BY COALESCE(m.sort_order, 0), p.name COLLATE NOCASE",
                )?;
                let rows = stmt
                    .query_map(params![category], |r| r.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                rows
            };
            let Some(idx) = ids.iter().position(|id| id == product_id) else { return Ok(false) };
            let other = if up {
                match idx.checked_sub(1) {
                    Some(o) => o,
                    None => return Ok(false),
                }
            } else if idx + 1 < ids.len() {
                idx + 1
            } else {
                return Ok(false);
            };
            ids.swap(idx, other);
            for (i, id) in ids.iter().enumerate() {
                let order = i64::try_from(i).unwrap_or(i64::MAX / 10).saturating_mul(10);
                tx.execute(
                    "INSERT INTO cafe_menu_items (product_id, sort_order) VALUES (?1, ?2)
                     ON CONFLICT(product_id) DO UPDATE SET sort_order = excluded.sort_order",
                    params![id, order],
                )?;
            }
            for id in &ids {
                super::config_sync::enqueue_current_tx(&tx, super::config_sync::KIND_MENU_ITEM, id)?;
            }
            tx.commit()?;
            Ok(true)
        })
    }
}
