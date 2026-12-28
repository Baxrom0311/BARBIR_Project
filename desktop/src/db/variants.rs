//! O'lcham / rang variantlari (module `variants`, docs/design/business-types.md): a product of a clothing / shoe
//! shop sells as a matrix of variants (size x color). Every variant has its own barcode, optional price and stock
//! (base units, `dona`). The product row keeps the TOTAL stock of its variants, so every report that reads
//! `products.stock_qty` stays right; a variant line moves both.
//!
//! Sync: `product_variant_upsert` (payload = [`ProductVariant`]); like products, the payload's `stock_qty` is never
//! applied by a receiver: stock only moves through `sale` / `stock_intake` events (their items carry `variant_id`).
//! A new variant starts at 0 and gets its stock through Kirim.
use crate::db::products::Product;
use crate::db::remote::RemoteOutcome;
use crate::db::{enqueue_outbox, new_id, now_iso, Database, DbError, DbResult};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

/// Size presets of the Variantlar form: (title, sizes).
pub const SIZE_PRESETS: [(&str, &[&str]); 3] = [
    ("Kiyim", &["S", "M", "L", "XL", "XXL"]),
    ("Poyabzal", &["36", "37", "38", "39", "40", "41", "42", "43", "44", "45", "46"]),
    ("Bolalar", &["98", "104", "110", "116", "122", "128", "134", "140", "146", "152"]),
];

/// Most sizes / colors of one grid (a typing slip must not create thousands of rows).
pub const MAX_GRID_SIDE: usize = 30;
const MAX_PART_LEN: usize = 24;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProductVariant {
    pub id: String,
    pub product_id: String,
    #[serde(default)]
    pub size: String,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub sku: String,
    /// Empty = no barcode of its own.
    #[serde(default)]
    pub barcode: String,
    /// `None` = the product's sale price.
    #[serde(default)]
    pub sale_price: Option<i64>,
    /// Base units (dona). Informational in the sync payload (never applied by a receiver).
    #[serde(default)]
    pub stock_qty: i64,
    #[serde(default = "default_true")]
    pub is_active: bool,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

fn default_true() -> bool {
    true
}

impl ProductVariant {
    /// `M · Qora`.
    pub fn short_label(&self) -> String {
        short_label(&self.size, &self.color)
    }
}

/// `M · Qora` (empty parts skipped).
pub fn short_label(size: &str, color: &str) -> String {
    [size.trim(), color.trim()].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · ")
}

/// `Ko'ylak · M · Qora`: the name of a variant line on the receipt.
pub fn variant_label(product_name: &str, size: &str, color: &str) -> String {
    let short = short_label(size, color);
    if short.is_empty() {
        product_name.to_string()
    } else {
        format!("{} · {short}", product_name.trim())
    }
}

/// `S, M; L` / one per line -> `["S", "M", "L"]`: trimmed, duplicates (case-insensitive) dropped, order kept.
pub fn parse_list(raw: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in raw.split(|c: char| matches!(c, ',' | ';' | '\n' | '/')) {
        let p: String = part.trim().chars().take(MAX_PART_LEN).collect();
        if !p.is_empty() && !out.iter().any(|o| o.eq_ignore_ascii_case(&p)) {
            out.push(p);
        }
    }
    out
}

/// The size x color matrix in display order (sizes outer). One side empty = the other side alone.
pub fn grid(sizes: &[String], colors: &[String]) -> Vec<(String, String)> {
    match (sizes.is_empty(), colors.is_empty()) {
        (true, true) => Vec::new(),
        (false, true) => sizes.iter().map(|s| (s.clone(), String::new())).collect(),
        (true, false) => colors.iter().map(|c| (String::new(), c.clone())).collect(),
        (false, false) => sizes.iter().flat_map(|s| colors.iter().map(move |c| (s.clone(), c.clone()))).collect(),
    }
}

/// EAN-13 check digit of 12 digits.
pub fn ean13_check(first12: &str) -> Option<char> {
    if first12.len() != 12 || !first12.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let sum: u32 = first12
        .chars()
        .enumerate()
        .map(|(i, c)| c.to_digit(10).unwrap_or(0) * if i % 2 == 0 { 1 } else { 3 })
        .sum();
    char::from_digit((10 - sum % 10) % 10, 10)
}

/// A shop-internal EAN-13 (`29` + 10 random digits + check digit) for a variant without its own barcode.
fn internal_barcode() -> String {
    let id = uuid::Uuid::new_v4();
    let n = u128::from_le_bytes(*id.as_bytes()) % 10_000_000_000;
    let first12 = format!("29{n:010}");
    match ean13_check(&first12) {
        Some(c) => format!("{first12}{c}"),
        None => first12,
    }
}

/// The product as a variant line sees it: the variant's label, price, stock and barcode; always sold by the piece.
/// `id` stays the product's id (checkout, stock and reports key on it; the line carries `variant_id` beside it).
pub fn overlay(p: &Product, v: &ProductVariant) -> Product {
    let mut out = p.clone();
    out.name = variant_label(&p.name, &v.size, &v.color);
    if !v.barcode.is_empty() {
        out.barcode = v.barcode.clone();
    }
    out.pack_barcode = None;
    out.pack_qty = 1;
    out.pack_sale_price = None;
    out.sale_price = v.sale_price.unwrap_or(p.sale_price);
    out.stock_qty = v.stock_qty;
    out.is_active = p.is_active && v.is_active;
    out
}

const COLS: &str =
    "id, product_id, size, color, sku, COALESCE(barcode, ''), sale_price, stock_qty, is_active, created_at, updated_at";

fn from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ProductVariant> {
    Ok(ProductVariant {
        id: r.get(0)?,
        product_id: r.get(1)?,
        size: r.get(2)?,
        color: r.get(3)?,
        sku: r.get(4)?,
        barcode: r.get(5)?,
        sale_price: r.get(6)?,
        stock_qty: r.get(7)?,
        is_active: r.get::<_, i64>(8)? != 0,
        created_at: r.get(9)?,
        updated_at: r.get(10)?,
    })
}

/// Idempotent schema of the clothing modules (variants, seasonal discounts, exchange links).
pub(crate) fn migrate(conn: &Connection) -> DbResult<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS product_variants (
            id TEXT PRIMARY KEY,
            product_id TEXT NOT NULL,
            size TEXT NOT NULL DEFAULT '',
            color TEXT NOT NULL DEFAULT '',
            sku TEXT NOT NULL DEFAULT '',
            barcode TEXT,
            sale_price INTEGER,
            stock_qty INTEGER NOT NULL DEFAULT 0,
            is_active INTEGER NOT NULL DEFAULT 1,
            created_at TEXT NOT NULL DEFAULT '',
            updated_at TEXT NOT NULL DEFAULT ''
        );
        CREATE INDEX IF NOT EXISTS idx_variants_product ON product_variants(product_id);
        CREATE UNIQUE INDEX IF NOT EXISTS idx_variants_barcode ON product_variants(barcode)
            WHERE barcode IS NOT NULL AND barcode <> '';
        CREATE TABLE IF NOT EXISTS discount_rules (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            percent INTEGER NOT NULL,
            starts_on TEXT NOT NULL,
            ends_on TEXT NOT NULL,
            scope TEXT NOT NULL DEFAULT 'all',
            categories TEXT NOT NULL DEFAULT '[]',
            product_ids TEXT NOT NULL DEFAULT '[]',
            is_active INTEGER NOT NULL DEFAULT 1,
            created_at TEXT NOT NULL DEFAULT '',
            updated_at TEXT NOT NULL DEFAULT ''
        );",
    )?;
    let cols = |table: &str| -> DbResult<Vec<String>> {
        let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
        let v = stmt.query_map([], |r| r.get::<_, String>(1))?.collect::<Result<Vec<_>, _>>()?;
        Ok(v)
    };
    let items = cols("sale_items")?;
    for (col, ddl) in [
        ("variant_id", "ALTER TABLE sale_items ADD COLUMN variant_id TEXT NOT NULL DEFAULT ''"),
        ("variant_label", "ALTER TABLE sale_items ADD COLUMN variant_label TEXT NOT NULL DEFAULT ''"),
        ("discount_uzs", "ALTER TABLE sale_items ADD COLUMN discount_uzs INTEGER NOT NULL DEFAULT 0"),
        ("discount_name", "ALTER TABLE sale_items ADD COLUMN discount_name TEXT NOT NULL DEFAULT ''"),
    ] {
        if !items.iter().any(|c| c == col) {
            conn.execute(ddl, [])?;
        }
    }
    if !cols("sales")?.iter().any(|c| c == "exchange_id") {
        conn.execute("ALTER TABLE sales ADD COLUMN exchange_id TEXT NOT NULL DEFAULT ''", [])?;
    }
    if !cols("stock_intakes")?.iter().any(|c| c == "variant_id") {
        conn.execute("ALTER TABLE stock_intakes ADD COLUMN variant_id TEXT NOT NULL DEFAULT ''", [])?;
    }
    Ok(())
}

/// The variant a checkout line sells (active, of that product), read inside the sale transaction.
pub(crate) fn load_for_sale(conn: &Connection, variant_id: &str, product_id: &str) -> DbResult<Option<ProductVariant>> {
    let v = conn
        .query_row(
            &format!("SELECT {COLS} FROM product_variants WHERE id = ?1 AND product_id = ?2 AND is_active = 1"),
            params![variant_id, product_id],
            from_row,
        )
        .optional()?;
    Ok(v)
}

/// Relative stock change of a variant (may go below zero, like products). `false` = unknown variant.
pub(crate) fn add_variant_stock(conn: &Connection, variant_id: &str, delta: i64) -> DbResult<bool> {
    let n = conn.execute(
        "UPDATE product_variants SET stock_qty = stock_qty + ?1 WHERE id = ?2",
        params![delta, variant_id],
    )?;
    Ok(n > 0)
}

fn get_conn(conn: &Connection, id: &str) -> DbResult<Option<ProductVariant>> {
    let v = conn
        .query_row(&format!("SELECT {COLS} FROM product_variants WHERE id = ?1"), params![id], from_row)
        .optional()?;
    Ok(v)
}

fn write_conn(conn: &Connection, v: &ProductVariant) -> DbResult<()> {
    let barcode: Option<&str> = Some(v.barcode.trim()).filter(|b| !b.is_empty());
    conn.execute(
        "INSERT INTO product_variants (id, product_id, size, color, sku, barcode, sale_price, stock_qty, is_active, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT(id) DO UPDATE SET
            product_id = excluded.product_id, size = excluded.size, color = excluded.color, sku = excluded.sku,
            barcode = excluded.barcode, sale_price = excluded.sale_price, is_active = excluded.is_active,
            updated_at = excluded.updated_at",
        params![
            v.id,
            v.product_id,
            v.size,
            v.color,
            v.sku,
            barcode,
            v.sale_price,
            v.stock_qty,
            i64::from(v.is_active),
            v.created_at,
            v.updated_at
        ],
    )?;
    Ok(())
}

/// A barcode is free for a variant when no other variant and no product (unit or pack barcode) uses it.
fn barcode_taken(conn: &Connection, barcode: &str, own_variant: &str) -> DbResult<bool> {
    let taken: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM product_variants WHERE barcode = ?1 AND id <> ?2)
             OR EXISTS(SELECT 1 FROM products WHERE barcode = ?1 OR pack_barcode = ?1)",
        params![barcode, own_variant],
        |r| r.get(0),
    )?;
    Ok(taken)
}

fn free_internal_barcode(conn: &Connection) -> DbResult<String> {
    for _ in 0..20 {
        let code = internal_barcode();
        if !barcode_taken(conn, &code, "")? {
            return Ok(code);
        }
    }
    Err(DbError::Validation("Shtrix-kod yaratib bo'lmadi, qayta urinib ko'ring".into()))
}

impl Database {
    /// Variants of a product in grid order (size order of creation, then color).
    pub fn list_variants(&self, product_id: &str, include_inactive: bool) -> DbResult<Vec<ProductVariant>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {COLS} FROM product_variants
                 WHERE product_id = ?1 AND (?2 = 1 OR is_active = 1)
                 ORDER BY created_at, rowid"
            ))?;
            let rows = stmt
                .query_map(params![product_id, i64::from(include_inactive)], from_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// How many active variants each product has (Ombor rows show "3 variant").
    pub fn variant_counts(&self) -> DbResult<std::collections::HashMap<String, i64>> {
        self.with_conn(|conn| {
            let mut stmt =
                conn.prepare("SELECT product_id, COUNT(*) FROM product_variants WHERE is_active = 1 GROUP BY product_id")?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
                .collect::<Result<std::collections::HashMap<_, _>, _>>()?;
            Ok(rows)
        })
    }

    /// Every active variant by product id (the phone's product list over Wi-Fi carries them).
    pub fn active_variants_by_product(&self) -> DbResult<std::collections::HashMap<String, Vec<ProductVariant>>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {COLS} FROM product_variants WHERE is_active = 1 ORDER BY created_at, rowid"
            ))?;
            let rows = stmt.query_map([], from_row)?.collect::<Result<Vec<_>, _>>()?;
            let mut out: std::collections::HashMap<String, Vec<ProductVariant>> = std::collections::HashMap::new();
            for v in rows {
                out.entry(v.product_id.clone()).or_default().push(v);
            }
            Ok(out)
        })
    }

    pub fn get_variant(&self, id: &str) -> DbResult<Option<ProductVariant>> {
        self.with_conn(|conn| get_conn(conn, id))
    }

    /// The active variant with this barcode and its (active) product.
    pub fn variant_by_barcode(&self, code: &str) -> DbResult<Option<(Product, ProductVariant)>> {
        let code = code.trim();
        if code.is_empty() {
            return Ok(None);
        }
        let found = self.with_conn(|conn| {
            let v = conn
                .query_row(
                    &format!("SELECT {COLS} FROM product_variants WHERE barcode = ?1 AND is_active = 1"),
                    params![code],
                    from_row,
                )
                .optional()?;
            Ok(v)
        })?;
        let Some(v) = found else { return Ok(None) };
        match self.get_product_by_id(&v.product_id) {
            Ok(p) if p.is_active => Ok(Some((p, v))),
            Ok(_) | Err(DbError::NotFound(_)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// A cart line's product: the variant view when `variant_id` is set, else the product itself.
    pub fn get_line_product(&self, product_id: &str, variant_id: Option<&str>) -> DbResult<Product> {
        let p = self.get_product_by_id(product_id)?;
        match variant_id {
            None => Ok(p),
            Some(vid) => {
                let v = self
                    .get_variant(vid)?
                    .filter(|v| v.product_id == p.id)
                    .ok_or_else(|| DbError::NotFound(format!("Variant topilmadi: {vid}")))?;
                Ok(overlay(&p, &v))
            }
        }
    }

    /// Creates the missing variants of the size x color grid (an existing inactive one is switched back on). Every
    /// new variant gets a shop-internal barcode; each change is queued as `product_variant_upsert`. Returns how
    /// many variants were created or re-activated.
    pub fn generate_variants(&self, product_id: &str, sizes: &[String], colors: &[String]) -> DbResult<usize> {
        if sizes.len() > MAX_GRID_SIDE || colors.len() > MAX_GRID_SIDE {
            return Err(DbError::Validation(format!("O'lcham va ranglar {MAX_GRID_SIDE} tadan oshmasin")));
        }
        let cells = grid(sizes, colors);
        if cells.is_empty() {
            return Err(DbError::Validation("Kamida bitta o'lcham yoki rang kiriting".into()));
        }
        let product = self.get_product_by_id(product_id)?;
        if product.is_weighed {
            return Err(DbError::Validation("Tarozi tovariga variant qo'shib bo'lmaydi".into()));
        }
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let existing: Vec<ProductVariant> = {
                let mut stmt = tx.prepare(&format!("SELECT {COLS} FROM product_variants WHERE product_id = ?1"))?;
                let rows = stmt.query_map(params![product_id], from_row)?.collect::<Result<Vec<_>, _>>()?;
                rows
            };
            let mut changed = 0usize;
            for (size, color) in cells.iter() {
                let now = now_iso();
                let same = existing
                    .iter()
                    .find(|v| v.size.eq_ignore_ascii_case(size) && v.color.eq_ignore_ascii_case(color));
                let v = match same {
                    Some(v) if v.is_active => continue,
                    Some(v) => ProductVariant { is_active: true, updated_at: now, ..v.clone() },
                    None => ProductVariant {
                        id: new_id(),
                        product_id: product_id.to_string(),
                        size: size.clone(),
                        color: color.clone(),
                        sku: String::new(),
                        barcode: free_internal_barcode(&tx)?,
                        sale_price: None,
                        stock_qty: 0,
                        is_active: true,
                        created_at: now.clone(),
                        updated_at: now,
                    },
                };
                write_conn(&tx, &v)?;
                enqueue_outbox(&tx, "product_variant_upsert", &v.id, &v)?;
                changed += 1;
            }
            tx.commit()?;
            Ok(changed)
        })
    }

    /// Edits one variant: barcode (empty = a new internal one), price (`None` = the product's price) and active flag.
    pub fn update_variant(
        &self,
        variant_id: &str,
        barcode: &str,
        sale_price: Option<i64>,
        is_active: bool,
    ) -> DbResult<ProductVariant> {
        if sale_price.is_some_and(|p| !(0..=10_000_000_000).contains(&p)) {
            return Err(DbError::Validation("Narx noto'g'ri".into()));
        }
        let clean = if barcode.trim().is_empty() {
            String::new()
        } else {
            crate::validation::validate_barcode(barcode, "Shtrix-kod")?
        };
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let mut v = get_conn(&tx, variant_id)?.ok_or_else(|| DbError::NotFound("Variant topilmadi".into()))?;
            let code = if clean.is_empty() { free_internal_barcode(&tx)? } else { clean.clone() };
            if barcode_taken(&tx, &code, &v.id)? {
                return Err(DbError::Validation(format!("Bu shtrix-kod boshqa tovarda bor: {code}")));
            }
            v.barcode = code;
            v.sale_price = sale_price;
            v.is_active = is_active;
            v.updated_at = now_iso();
            write_conn(&tx, &v)?;
            enqueue_outbox(&tx, "product_variant_upsert", &v.id, &v)?;
            tx.commit()?;
            Ok(v)
        })
    }

    /// Kirim of one variant: `qty` dona at `unit_cost` so'm each, paid in full (no supplier debt).
    pub fn record_variant_intake(
        &self,
        variant_id: &str,
        qty: i64,
        unit_cost: i64,
        supplier_name: &str,
        created_by: &str,
    ) -> DbResult<crate::db::intake::StockIntakeRecord> {
        let v = self.get_variant(variant_id)?.ok_or_else(|| DbError::NotFound("Variant topilmadi".into()))?;
        let total = qty.checked_mul(unit_cost.max(0)).ok_or_else(|| DbError::Validation("Summa juda katta".into()))?;
        let input = crate::db::intake::IntakeInput {
            supplier_id: None,
            supplier_name: supplier_name.to_string(),
            product_id: v.product_id.clone(),
            packs_qty: 0,
            units_qty: qty,
            entered_as_pack_cost: false,
            entered_price: unit_cost,
            paid_uzs: total,
            notes: String::new(),
            created_by: created_by.to_string(),
        };
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let rec = Self::record_intake_variant_in(&tx, input, None, None, Some(variant_id))?;
            tx.commit()?;
            Ok(rec)
        })
    }
}

/// Pulled `product_variant_upsert`: last writer wins by `updated_at`; the payload's stock is never applied (a new
/// variant starts at 0, an existing one keeps its stock). A barcode another variant / product already uses is
/// dropped (the variant is kept without it) instead of failing the event.
pub(crate) fn apply_remote(conn: &Connection, payload: &serde_json::Value) -> DbResult<RemoteOutcome> {
    let mut v: ProductVariant = serde_json::from_value(payload.clone())
        .map_err(|e| DbError::Validation(format!("product_variant_upsert: {e}")))?;
    v.id = v.id.trim().to_string();
    v.product_id = v.product_id.trim().to_string();
    if v.id.is_empty() || v.product_id.is_empty() {
        return Err(DbError::Validation("product_variant_upsert: id va product_id kerak".into()));
    }
    let mut warnings = Vec::new();
    let local = get_conn(conn, &v.id)?;
    if let Some(l) = &local {
        if !crate::cafe::features::remote_features_newer(&v.updated_at, &l.updated_at) {
            return Ok(RemoteOutcome::Ignored);
        }
        v.stock_qty = l.stock_qty;
    } else {
        v.stock_qty = 0;
    }
    v.barcode = v.barcode.trim().to_string();
    if !v.barcode.is_empty() && barcode_taken(conn, &v.barcode, &v.id)? {
        warnings.push(format!("Variant shtrix-kodi boshqa tovarda bor: {}", v.barcode));
        v.barcode = String::new();
    }
    if v.created_at.is_empty() {
        v.created_at = v.updated_at.clone();
    }
    write_conn(conn, &v)?;
    Ok(RemoteOutcome::Applied { catalog_changed: true, warnings })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_lists_and_grid() {
        assert_eq!(variant_label("Ko'ylak", "M", "Qora"), "Ko'ylak · M · Qora");
        assert_eq!(variant_label("Tufli", "42", ""), "Tufli · 42");
        assert_eq!(variant_label("Sharf", "", ""), "Sharf");
        assert_eq!(parse_list(" S, M;m / L\nXL,, "), vec!["S", "M", "L", "XL"]);
        let s = parse_list("S, M");
        let c = parse_list("Qora, Oq");
        assert_eq!(
            grid(&s, &c),
            vec![
                ("S".to_string(), "Qora".to_string()),
                ("S".into(), "Oq".into()),
                ("M".into(), "Qora".into()),
                ("M".into(), "Oq".into())
            ]
        );
        assert_eq!(grid(&s, &[]).len(), 2);
        assert_eq!(grid(&[], &c)[1], (String::new(), "Oq".to_string()));
        assert!(grid(&[], &[]).is_empty());
        assert_eq!(SIZE_PRESETS[1].1.len(), 11, "Poyabzal 36-46");
        assert_eq!(SIZE_PRESETS[2].1.first(), Some(&"98"));
        assert_eq!(SIZE_PRESETS[2].1.last(), Some(&"152"));
        assert_eq!(ean13_check("400638133393"), Some('1'));
        let code = internal_barcode();
        assert_eq!(code.len(), 13);
        assert!(code.starts_with("29"));
        assert_eq!(ean13_check(&code[..12]), code.chars().last());
    }
}
