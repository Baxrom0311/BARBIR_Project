use crate::db::{enqueue_outbox, new_id, now_iso, Database, DbError, DbResult};
use crate::validation::{validate_barcode, validate_entity_name};
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Product {
    pub id: String,
    pub name: String,
    pub barcode: String,
    pub pack_barcode: Option<String>,
    pub category: String,
    pub pack_qty: i64,
    /// Absent in catalog edits from Mobile (stock is delta-driven); such events must still parse.
    #[serde(default)]
    pub stock_qty: i64,
    pub min_stock_qty: i64,
    pub cost_price: i64,
    pub sale_price: i64,
    pub pack_sale_price: Option<i64>,
    pub is_marked: bool,
    /// Mobile edits omit it (a plain edit never changes the flag); an absent flag means "active".
    #[serde(default = "default_true")]
    pub is_active: bool,
    pub created_at: String,
    pub updated_at: String,
    /// Short code the cashier can type on the kassa (unique per shop, case-insensitive). Old payloads and
    /// Mobile catalog edits omit it, so it must default to empty.
    #[serde(default)]
    pub sku: String,
    /// Sold by weight (kg) from a scale; its SKU is auto-numbered 1, 2, 3 ...
    #[serde(default)]
    pub is_weighed: bool,
    /// Unit of measure: `dona` (default), `kg`, `litr` or `metr`. Every measured unit keeps `is_weighed = true`
    /// (quantity in thousandths of the unit, price per whole unit). Old payloads omit it: `is_weighed` then means kg.
    #[serde(default)]
    pub unit: String,
    /// Reorder threshold in base units: at or below it the product goes to "Buyurtma ro'yxati". 0 = not set.
    #[serde(default)]
    pub min_qty: i64,
    /// Wanted stock after an order, in base units. 0 = not set (the list then suggests `min_qty * 2`).
    #[serde(default)]
    pub max_qty: i64,
}

impl Product {
    /// Canonical unit code of this product: `dona`, `kg`, `litr` or `metr`.
    pub fn unit_code(&self) -> &'static str {
        crate::weight::unit_of(self.is_weighed, &self.unit)
    }
}

/// Longest allowed SKU. Kept well below any barcode length so a scanned barcode can never be read as a SKU.
pub const MAX_SKU_LEN: usize = 10;
/// All-digit SKUs are PLU numbers of the scale labels (5 digits there); never longer than this.
pub const MAX_NUMERIC_SKU_LEN: usize = 6;

/// Strips leading zeros of an all-digit SKU (`"007"` -> `"7"`, `"000"` -> `"0"`); other codes are returned as is.
pub fn canonical_sku(raw: &str) -> String {
    let t = raw.trim();
    if !t.is_empty() && t.chars().all(|c| c.is_ascii_digit()) {
        let stripped = t.trim_start_matches('0');
        return if stripped.is_empty() { "0".to_string() } else { stripped.to_string() };
    }
    t.to_string()
}

/// Normalises a user-typed SKU: trims it and validates length/charset. Empty is allowed (means "no SKU").
/// Numeric SKUs lose their leading zeros (`01` is the same code as `1`) and have at most 6 digits.
pub fn normalize_sku(raw: &str) -> DbResult<String> {
    let sku = raw.trim();
    if sku.is_empty() {
        return Ok(String::new());
    }
    if sku.chars().count() > MAX_SKU_LEN
        || !sku.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(DbError::Validation(format!(
            "SKU kodi ko'pi bilan {MAX_SKU_LEN} ta lotin harf, raqam, '-' yoki '_' belgisidan iborat bo'lishi kerak!"
        )));
    }
    let canon = canonical_sku(sku);
    if canon.chars().all(|c| c.is_ascii_digit()) && canon.len() > MAX_NUMERIC_SKU_LEN {
        return Err(DbError::Validation(format!(
            "Raqamli SKU kodi ko'pi bilan {MAX_NUMERIC_SKU_LEN} xonali bo'lishi kerak!"
        )));
    }
    Ok(canon)
}

/// Name of the ACTIVE product (other than `exclude_id`) that already uses `sku`. Case-insensitive, and a numeric
/// SKU also collides with an old stored value that only differs by leading zeros (`1` vs `01`).
pub(crate) fn sku_taken_by(conn: &rusqlite::Connection, sku: &str, exclude_id: &str) -> DbResult<Option<String>> {
    let canon = canonical_sku(sku);
    if canon.is_empty() {
        return Ok(None);
    }
    let numeric = canon.chars().all(|c| c.is_ascii_digit());
    Ok(conn
        .query_row(
            "SELECT name FROM products
             WHERE is_active = 1 AND id != ?2 AND sku <> ''
               AND (sku = ?1 COLLATE NOCASE
                    OR (?3 = 1 AND sku NOT GLOB '*[^0-9]*'
                        AND (CASE WHEN LTRIM(sku, '0') = '' THEN '0' ELSE LTRIM(sku, '0') END) = ?1))
             LIMIT 1",
            params![canon, exclude_id, i64::from(numeric)],
            |r| r.get::<_, String>(0),
        )
        .optional()?)
}

/// True when changing the unit of this product (dona <-> kg) would corrupt numbers: it has stock or any history.
pub(crate) fn has_stock_or_history(conn: &rusqlite::Connection, product_id: &str) -> DbResult<bool> {
    let stock: i64 = conn
        .query_row("SELECT stock_qty FROM products WHERE id = ?1", params![product_id], |r| r.get(0))
        .optional()?
        .unwrap_or(0);
    if stock != 0 {
        return Ok(true);
    }
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sale_items WHERE product_id = ?1)
             OR EXISTS(SELECT 1 FROM stock_intakes WHERE product_id = ?1)",
        params![product_id],
        |r| r.get(0),
    )?)
}

/// Queues a `product_upsert`. Stock never travels in it (it moves only through events), so the payload always
/// carries `stock_qty = 0`; the local row keeps its real value. `event_id` republishes under a phone's own id.
pub(crate) fn enqueue_product_upsert(
    conn: &rusqlite::Connection,
    event_id: Option<&str>,
    product: &Product,
) -> DbResult<()> {
    let mut wire = product.clone();
    wire.stock_qty = 0;
    // Tax codes (MXIK, package code, VAT %) travel with the product when this kassa has them.
    let mut payload = serde_json::to_value(&wire)?;
    crate::db::profile_sync::add_tax_fields(conn, &mut payload, &wire.id)?;
    match event_id {
        Some(id) => {
            crate::db::enqueue_outbox_as(conn, id, "product_upsert", &wire.id, &payload)?;
        }
        None => enqueue_outbox(conn, "product_upsert", &wire.id, &payload)?,
    }
    Ok(())
}

/// True when a scanned/typed code could be a SKU (so it is worth an exact SKU lookup after barcodes miss).
pub fn looks_like_sku(code: &str) -> bool {
    let c = code.trim();
    !c.is_empty()
        && c.chars().count() <= MAX_SKU_LEN
        && c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
}

/// Optional extras of a product edit. `None` keeps whatever the product already has (or empty / false for
/// a brand new product), so callers that know nothing about SKUs can never wipe them.
#[derive(Debug, Clone, Default)]
pub struct ProductExtras {
    pub sku: Option<String>,
    pub is_weighed: Option<bool>,
}

impl Product {
    pub fn effective_pack_sale_price(&self) -> i64 {
        self.pack_sale_price
            .unwrap_or_else(|| self.sale_price.saturating_mul(self.pack_qty.max(1)))
    }

    pub fn effective_pack_cost_price(&self) -> i64 {
        self.cost_price.saturating_mul(self.pack_qty.max(1))
    }

    pub fn margin_percent(&self) -> f64 {
        if self.cost_price <= 0 {
            return 0.0;
        }
        ((self.sale_price - self.cost_price) as f64 / self.cost_price as f64) * 100.0
    }

    pub fn is_out_of_stock(&self) -> bool {
        self.stock_qty <= 0
    }

    pub fn is_low_stock(&self) -> bool {
        self.stock_qty > 0 && self.stock_qty <= self.min_stock_qty
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpsertProductInput {
    pub id: Option<String>,
    pub name: String,
    pub barcode: String,
    pub pack_barcode: Option<String>,
    pub category: String,
    pub pack_qty: i64,
    pub stock_qty: i64,
    pub min_stock_qty: i64,
    pub cost_price: i64,
    pub sale_price: i64,
    pub pack_sale_price: Option<i64>,
    pub is_marked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProductFilter {
    All,
    LowStock,
    OutOfStock,
    Category,
}

#[derive(Debug, Clone)]
pub struct ScanMatch {
    pub product: Product,
    pub matched_pack_barcode: bool,
}

fn compare_iso_timestamps(remote_ts: &str, local_ts: &str) -> (bool, bool) {
    if let (Ok(r), Ok(l)) = (
        chrono::DateTime::parse_from_rfc3339(remote_ts.trim()),
        chrono::DateTime::parse_from_rfc3339(local_ts.trim()),
    ) {
        return (r > l, r == l);
    }
    (remote_ts > local_ts, remote_ts == local_ts)
}

pub(crate) fn map_product_row(row: &Row<'_>) -> rusqlite::Result<Product> {
    Ok(Product {
        id: row.get(0)?,
        name: row.get(1)?,
        barcode: row.get(2)?,
        pack_barcode: row.get(3)?,
        category: row.get(4)?,
        pack_qty: row.get(5)?,
        stock_qty: row.get(6)?,
        min_stock_qty: row.get(7)?,
        cost_price: row.get(8)?,
        sale_price: row.get(9)?,
        pack_sale_price: row.get(10)?,
        is_marked: row.get::<_, i64>(11)? != 0,
        is_active: row.get::<_, i64>(12)? != 0,
        created_at: row.get(13)?,
        updated_at: row.get(14)?,
        sku: row.get(15)?,
        is_weighed: row.get::<_, i64>(16)? != 0,
        unit: row.get(17)?,
        min_qty: row.get(18)?,
        max_qty: row.get(19)?,
    })
}

/// Category of a product saved without one (the form no longer pre-selects "Ichimliklar").
pub const DEFAULT_CATEGORY: &str = "Boshqa";

fn default_true() -> bool {
    true
}

pub(crate) const PRODUCT_SELECT_COLS: &str = "id, name, barcode, pack_barcode, category, pack_qty, stock_qty, min_stock_qty, cost_price, sale_price, pack_sale_price, is_marked, is_active, created_at, updated_at, sku, is_weighed, unit, min_qty, max_qty";

impl Database {
    pub fn upsert_product(&self, input: UpsertProductInput) -> DbResult<Product> {
        self.upsert_product_with(input, ProductExtras::default())
    }

    /// Next free automatic SKU: one above the highest numeric SKU of any ACTIVE product (1 for the first product,
    /// 878 for the 878th), skipping anything already taken. One counter for dona and weighed goods (the number of
    /// a weighed product is its scale code). Must run inside the write transaction so two saves can never receive
    /// the same number.
    pub(crate) fn next_weighed_sku(tx: &rusqlite::Connection) -> DbResult<String> {
        next_auto_sku(tx)
    }

    pub fn upsert_product_with(&self, input: UpsertProductInput, extras: ProductExtras) -> DbResult<Product> {
        self.upsert_product_with_actor(input, extras, "Ombor")
    }

    /// Create/edit a product. A new product's initial stock, or a changed `stock_qty` on edit, travels as a
    /// `stock_adjust` event (signed delta) in the same transaction; the `product_upsert` itself never carries stock.
    pub fn upsert_product_with_actor(
        &self,
        input: UpsertProductInput,
        extras: ProductExtras,
        actor: &str,
    ) -> DbResult<Product> {
        self.upsert_product_unit_actor(input, extras, None, actor)
    }

    /// Like [`Self::upsert_product_with`] with an explicit unit (`dona` / `kg` / `litr` / `metr`). A given unit wins
    /// over `extras.is_weighed`; without it the product keeps its current unit (`is_weighed` alone means kg).
    pub fn upsert_product_with_unit(
        &self,
        input: UpsertProductInput,
        extras: ProductExtras,
        unit: &str,
    ) -> DbResult<Product> {
        self.upsert_product_unit_actor(input, extras, Some(unit), "Ombor")
    }

    pub fn upsert_product_unit_actor(
        &self,
        input: UpsertProductInput,
        extras: ProductExtras,
        unit: Option<&str>,
        actor: &str,
    ) -> DbResult<Product> {
        let requested_sku = match extras.sku.as_deref() {
            Some(raw) => Some(normalize_sku(raw)?),
            None => None,
        };
        let name = validate_entity_name(&input.name, "Tovar nomi", 2, 120)?;
        let barcode = validate_barcode(&input.barcode, "Shtrix-kod")?;
        if input.stock_qty < 0 {
            return Err(DbError::Validation(
                "Qoldiq soni manfiy bo'lishi mumkin emas!".into(),
            ));
        }
        if input.min_stock_qty < 0 {
            return Err(DbError::Validation(
                "Minimal qoldiq chegarasi manfiy bo'lishi mumkin emas!".into(),
            ));
        }
        if input.cost_price < 0 {
            return Err(DbError::Validation(
                "Kelish narxi manfiy bo'lishi mumkin emas!".into(),
            ));
        }
        if input.sale_price <= 0 {
            return Err(DbError::Validation(
                "Sotish narxi 0 dan katta bo'lishi shart!".into(),
            ));
        }
        if input.cost_price > 0 && input.sale_price < input.cost_price {
            return Err(DbError::Validation(
                "Sotish narxi kelish narxidan kam bo'lishi mumkin emas! Narxni tekshiring.".into(),
            ));
        }
        let pack_qty = input.pack_qty.max(1);
        let pack_barcode = match input.pack_barcode.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(pb_raw) => {
                let pb = validate_barcode(pb_raw, "Blok shtrix-kodi")?;
                if pb == barcode {
                    return Err(DbError::Validation(
                        "Blok shtrix-kodi dona shtrix-kodi bilan bir xil bo'lishi mumkin emas!"
                            .into(),
                    ));
                }
                Some(pb)
            }
            None => None,
        };
        if let Some(psp) = input.pack_sale_price {
            if psp <= 0 {
                return Err(DbError::Validation(
                    "Blok sotish narxi 0 dan katta bo'lishi kerak!".into(),
                ));
            }
            if input.cost_price > 0 && psp < input.cost_price.saturating_mul(pack_qty) {
                return Err(DbError::Validation(
                    "Blok sotish narxi blok kelish narxidan kam bo'lishi mumkin emas! Narxni tekshiring."
                        .into(),
                ));
            }
        }
        let category = if input.category.trim().is_empty() {
            DEFAULT_CATEGORY.to_string()
        } else {
            input.category.trim().to_string()
        };

        let now = now_iso();
        let id = input.id.unwrap_or_else(new_id);

        self.with_conn(|conn| {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let existing: Option<(String, String, bool, i64, String)> = tx
                .query_row(
                    "SELECT created_at, sku, is_weighed, stock_qty, unit FROM products WHERE id = ?1",
                    params![id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0, r.get(3)?, r.get(4)?)),
                )
                .optional()?;
            let is_new = existing.is_none();
            let (existing_created, existing_sku, existing_weighed, existing_stock, existing_unit_raw) = match existing {
                Some((c, s, w, st, u)) => (Some(c), s, w, st, u),
                None => (None, String::new(), false, 0, String::new()),
            };
            let existing_unit = crate::weight::unit_of(existing_weighed, &existing_unit_raw);
            let wanted_unit: &'static str = match unit {
                Some(u) => crate::weight::normalize_unit(u),
                None => match extras.is_weighed {
                    Some(true) if existing_weighed => existing_unit,
                    Some(true) => "kg",
                    Some(false) => "dona",
                    None => existing_unit,
                },
            };
            let is_weighed = wanted_unit != "dona";
            if !is_new && wanted_unit != existing_unit && has_stock_or_history(&tx, &id)? {
                return Err(DbError::Validation(
                    "Mavjud tovarning o'lchov birligini (dona/kg/litr/metr) o'zgartirib bo'lmaydi: omborda qoldiq yoki sotuv/kirim tarixi bor. Yangi tovar yarating."
                        .into(),
                ));
            }
            // Weighed goods are counted in grams with pack_qty = 1: pack fields do not exist for them.
            let pack_qty = if is_weighed { 1 } else { pack_qty };
            let pack_barcode = if is_weighed { None } else { pack_barcode };
            let pack_sale_price = if is_weighed { None } else { input.pack_sale_price };
            if is_weighed
                && (input.stock_qty > crate::weight::MAX_WEIGHT_G
                    || input.min_stock_qty > crate::weight::MAX_WEIGHT_G)
            {
                return Err(DbError::Validation("Miqdor juda katta (eng ko'pi 100 000 birlik)".into()));
            }
            // Friendly Uzbek duplicate barcode / pack_barcode validation (no raw SQLite UNIQUE error!)
            if let Some(clash_name) = tx
                .query_row(
                    "SELECT name FROM products WHERE barcode = ?1 AND id != ?2 AND is_active = 1 LIMIT 1",
                    params![barcode, id],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
            {
                return Err(DbError::Validation(format!(
                    "Bu shtrix-kodli tovar omborda allaqachon mavjud: {clash_name}"
                )));
            }
            if let Some(ref pb) = pack_barcode {
                if let Some(clash_name) = tx
                    .query_row(
                        "SELECT name FROM products WHERE pack_barcode = ?1 AND id != ?2 AND is_active = 1 LIMIT 1",
                        params![pb, id],
                        |r| r.get::<_, String>(0),
                    )
                    .optional()?
                {
                    return Err(DbError::Validation(format!(
                        "Bu blok shtrix-kodi boshqa tovarda band: {clash_name}"
                    )));
                }
            }

            let created_at = existing_created.unwrap_or_else(|| now.clone());

            // The SKU is never optional: a typed code wins, otherwise the product keeps its code, otherwise it gets
            // the next automatic number (also an old product that never had one).
            let mut sku = requested_sku.clone().filter(|v| !v.is_empty()).unwrap_or_else(|| existing_sku.clone());
            if sku.is_empty() {
                sku = next_auto_sku(&tx)?;
            }
            if !sku.is_empty() {
                if let Some(clash_name) = sku_taken_by(&tx, &sku, &id)? {
                    return Err(DbError::Validation(format!(
                        "Bu SKU kod boshqa tovarda band: {clash_name}"
                    )));
                }
            }

            tx.execute(
                "INSERT INTO products (
                    id, name, barcode, pack_barcode, category, pack_qty, stock_qty,
                    min_stock_qty, cost_price, sale_price, pack_sale_price, is_marked,
                    is_active, created_at, updated_at, sku, is_weighed, unit
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 1, ?13, ?14, ?15, ?16, ?17)
                ON CONFLICT(id) DO UPDATE SET
                    name = excluded.name,
                    barcode = excluded.barcode,
                    pack_barcode = excluded.pack_barcode,
                    category = excluded.category,
                    pack_qty = excluded.pack_qty,
                    stock_qty = excluded.stock_qty,
                    min_stock_qty = excluded.min_stock_qty,
                    cost_price = excluded.cost_price,
                    sale_price = excluded.sale_price,
                    pack_sale_price = excluded.pack_sale_price,
                    is_marked = excluded.is_marked,
                    sku = excluded.sku,
                    is_weighed = excluded.is_weighed,
                    unit = excluded.unit,
                    updated_at = excluded.updated_at",
                params![
                    id,
                    name,
                    barcode,
                    pack_barcode,
                    category,
                    pack_qty,
                    input.stock_qty,
                    input.min_stock_qty.max(0),
                    input.cost_price.max(0),
                    input.sale_price.max(0),
                    pack_sale_price,
                    if input.is_marked { 1 } else { 0 },
                    created_at,
                    now,
                    sku,
                    if is_weighed { 1 } else { 0 },
                    wanted_unit,
                ],
            )?;

            // A plain edit never changes the order thresholds (they have their own setter).
            let (keep_min_qty, keep_max_qty): (i64, i64) = tx
                .query_row("SELECT min_qty, max_qty FROM products WHERE id = ?1", params![id], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })
                .optional()?
                .unwrap_or((0, 0));
            let product = Product {
                id: id.clone(),
                name,
                barcode,
                pack_barcode,
                category,
                pack_qty,
                stock_qty: input.stock_qty,
                min_stock_qty: input.min_stock_qty.max(0),
                cost_price: input.cost_price.max(0),
                sale_price: input.sale_price.max(0),
                pack_sale_price,
                is_marked: input.is_marked,
                is_active: true,
                created_at,
                updated_at: now,
                sku,
                is_weighed,
                unit: wanted_unit.to_string(),
                min_qty: keep_min_qty,
                max_qty: keep_max_qty,
            };

            enqueue_product_upsert(&tx, None, &product)?;
            let delta = input.stock_qty - existing_stock;
            if delta != 0 {
                let adjust_id = new_id();
                let payload = serde_json::json!({
                    "id": adjust_id,
                    "product_id": product.id,
                    "barcode": product.barcode,
                    "delta_base": delta,
                    "reason": if is_new { "initial" } else { "manual" },
                    "created_by": actor,
                    "created_at": product.updated_at,
                });
                crate::db::enqueue_outbox_as(&tx, &adjust_id, "stock_adjust", &product.id, &payload)?;
            }
            tx.commit()?;
            Ok(product)
        })
    }

    /// Safely soft-deletes a product (`is_active = 0`) so historical receipts, sales,
    /// and intakes NEVER fail foreign-key constraints, while freeing the barcode &
    /// pack_barcode for immediate reuse and syncing the deletion to Mobile/Cloud!
    pub fn delete_product(&self, id: &str) -> DbResult<String> {
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let sql = format!("SELECT {PRODUCT_SELECT_COLS} FROM products WHERE id = ?1 AND is_active = 1");
            let mut prod = tx
                .query_row(&sql, params![id], map_product_row)
                .optional()?
                .ok_or_else(|| DbError::NotFound(format!("Tovar topilmadi: {id}")))?;

            let archived_barcode = if prod.barcode.starts_with("deleted-") {
                prod.barcode.clone()
            } else {
                format!("deleted-{}-{}", prod.id, prod.barcode)
            };

            tx.execute(
                "UPDATE products SET
                    is_active = 0,
                    barcode = ?1,
                    pack_barcode = NULL,
                    sku = '',
                    updated_at = ?2
                 WHERE id = ?3",
                params![archived_barcode, now, prod.id],
            )?;

            let deleted_name = prod.name.clone();
            prod.is_active = false;
            prod.pack_barcode = None;
            prod.sku = String::new();
            prod.updated_at = now;
            enqueue_product_upsert(&tx, None, &prod)?;
            tx.commit()?;
            Ok(deleted_name)
        })
    }

    /// Merges remote products pulled from Go Server (created/updated via Mobile Kirim,
    /// Inventarizatsiya, Spisaniye, Delete, or another terminal) into local SQLite WITHOUT
    /// re-enqueueing to `sync_outbox`. Matches by `id` OR `barcode` so there is never
    /// a `UNIQUE(barcode)` collision, and only updates when remote data is newer or changed.
    pub fn merge_remote_products(&self, remote: &[Product]) -> DbResult<usize> {
        self.merge_remote_products_with(remote, true)
    }

    /// Same as `merge_remote_products`, but with `overwrite_stock = false` an EXISTING product keeps its local
    /// `stock_qty` (stock must only change through delta events: sale, intake, writeoff, audit). Used for
    /// catalog edits coming from Mobile so a stale snapshot can never reset the live stock level.
    pub fn merge_remote_products_with(&self, remote: &[Product], overwrite_stock: bool) -> DbResult<usize> {
        if remote.is_empty() {
            return Ok(0);
        }
        let (n, warnings) = self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let (changed, warnings) = Self::merge_remote_products_tx(&tx, remote, overwrite_stock)?;
            tx.commit()?;
            Ok((changed.len(), warnings))
        })?;
        for w in &warnings {
            self.record_warn("Katalog yangilanishi", w, "");
        }
        if n > 0 {
            self.retry_deferred_remote_events();
        }
        Ok(n)
    }

    /// A catalog edit made on a phone, applied over Wi-Fi: the local merge AND the cloud copy (outbox entry under
    /// the phone's own event id, so no other kassa applies it twice) commit in ONE transaction. A crash can
    /// therefore never leave the edit applied locally but missing from the cloud queue.
    /// Returns how many products changed.
    #[cfg(test)]
    pub fn merge_phone_product_edit(&self, product: Product, phone_event_id: &str) -> DbResult<usize> {
        let (n, warnings) = self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let r = Self::merge_phone_product_edit_in(&tx, &product, phone_event_id, None)?;
            tx.commit()?;
            Ok(r)
        })?;
        for w in &warnings {
            self.record_warn("Telefon tahriri", w, phone_event_id);
        }
        Ok(n)
    }

    /// Transaction-owned part of [`Self::merge_phone_product_edit`] (the caller commits and logs the warnings).
    /// `track_stock` = the cafe flag of the phone's payload (`None` = absent: keep the local value and forward
    /// the edit without it, exactly as before for shops).
    pub(crate) fn merge_phone_product_edit_in(
        tx: &rusqlite::Connection,
        product: &Product,
        phone_event_id: &str,
        track_stock: Option<bool>,
    ) -> DbResult<(usize, Vec<String>)> {
        let (changed, mut warnings) = Self::merge_remote_products_tx(tx, std::slice::from_ref(product), false)?;
        let mut count = changed.len();
        let Some(wanted) = track_stock else {
            for local_id in &changed {
                let sql = format!("SELECT {PRODUCT_SELECT_COLS} FROM products WHERE id = ?1");
                let merged = tx.query_row(&sql, params![local_id], map_product_row)?;
                enqueue_product_upsert(tx, Some(phone_event_id), &merged)?;
            }
            return Ok((count, warnings));
        };
        // The phone's `track_stock` is applied whenever it differs from the local value, even when nothing else of
        // the product changed (the merge then reports no change, e.g. only "Qoldiqsiz taom" was toggled).
        let mut targets: Vec<(String, bool)> = changed.iter().map(|id| (id.clone(), true)).collect();
        if targets.is_empty() {
            let bc = product.barcode.trim();
            if !bc.is_empty() && !product.name.trim().is_empty() {
                let local: Option<String> = tx
                    .query_row(
                        "SELECT id FROM products WHERE id = ?1 OR barcode = ?2 LIMIT 1",
                        params![product.id, bc],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(id) = local {
                    targets.push((id, false));
                }
            }
        }
        for (local_id, merged_changed) in targets {
            let current = crate::cafe::menu::tracks_stock(tx, &local_id)?;
            let mut track = wanted;
            if track && !current {
                let has_recipe: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM cafe_recipes WHERE product_id = ?1)",
                    params![local_id],
                    |r| r.get(0),
                )?;
                if has_recipe {
                    // Same rule as Database::set_track_stock: a recipe dish never tracks its own stock.
                    warnings.push(format!(
                        "{}: texnik kartasi bor taom qoldiqli qilinmadi (telefon tahriri)",
                        product.name.trim()
                    ));
                    track = current;
                }
            }
            if !merged_changed && track == current {
                continue;
            }
            if merged_changed {
                tx.execute(
                    "UPDATE products SET track_stock = ?1 WHERE id = ?2",
                    params![i64::from(track), local_id],
                )?;
            } else {
                // Only the flag changed: bump updated_at so the other kassas (newer-wins) take it too.
                tx.execute(
                    "UPDATE products SET track_stock = ?1, updated_at = ?2 WHERE id = ?3",
                    params![i64::from(track), now_iso(), local_id],
                )?;
                count += 1;
            }
            let sql = format!("SELECT {PRODUCT_SELECT_COLS} FROM products WHERE id = ?1");
            let merged = tx.query_row(&sql, params![local_id], map_product_row)?;
            // Same wire shape as enqueue_product_upsert (stock never travels) + `track_stock`.
            let mut wire = serde_json::to_value(&merged)?;
            if let Some(obj) = wire.as_object_mut() {
                obj.insert("stock_qty".into(), serde_json::Value::from(0));
                obj.insert("track_stock".into(), serde_json::Value::from(track));
            }
            crate::db::enqueue_outbox_as(tx, phone_event_id, "product_upsert", &merged.id, &wire)?;
        }
        Ok((count, warnings))
    }

    /// Merge loop shared by [`Self::merge_remote_products_with`] and [`Self::merge_phone_product_edit`]; returns the
    /// local ids of the changed products. The caller owns the transaction.
    fn merge_remote_products_tx(
        tx: &rusqlite::Connection,
        remote: &[Product],
        overwrite_stock: bool,
    ) -> DbResult<(Vec<String>, Vec<String>)> {
        {
            let mut changed: Vec<String> = Vec::new();
            let mut warnings: Vec<String> = Vec::new();

            for rp in remote {
                let bc = rp.barcode.trim();
                let name = rp.name.trim();
                if bc.is_empty() || name.is_empty() {
                    continue;
                }
                let pack_barcode = rp
                    .pack_barcode
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string);

                let local_existing: Option<(String, String, i64, i64, i64, String, bool, String)> = tx
                    .query_row(
                        "SELECT id, updated_at, stock_qty, cost_price, sale_price, name, is_active, barcode
                         FROM products
                         WHERE id = ?1 OR barcode = ?2
                         LIMIT 1",
                        params![rp.id, bc],
                        |row| {
                            Ok((
                                row.get(0)?,
                                row.get(1)?,
                                row.get(2)?,
                                row.get(3)?,
                                row.get(4)?,
                                row.get(5)?,
                                row.get::<_, i64>(6)? != 0,
                                row.get(7)?,
                            ))
                        },
                    )
                    .optional()?;

                if let Some((
                    local_id,
                    local_updated,
                    local_stock,
                    local_cost,
                    local_sale,
                    local_name,
                    local_active,
                    local_barcode,
                )) = local_existing
                {
                    let (is_newer, is_same_ts) = compare_iso_timestamps(&rp.updated_at, &local_updated);
                    let differs_same_ts = is_same_ts
                        && ((overwrite_stock && rp.stock_qty != local_stock)
                            || rp.cost_price != local_cost
                            || rp.sale_price != local_sale
                            || name != local_name
                            || rp.is_active != local_active);
                    if !is_newer && !differs_same_ts {
                        continue;
                    }

                    if !rp.is_active {
                        // Remote soft-delete: archive barcode using full unique UUID so it can be reused cleanly!
                        let archived_bc = if local_barcode.starts_with("deleted-") {
                            local_barcode
                        } else {
                            format!("deleted-{local_id}-{local_barcode}")
                        };
                        tx.execute(
                            "UPDATE products SET
                                is_active = 0,
                                barcode = ?1,
                                pack_barcode = NULL,
                                sku = '',
                                updated_at = ?2
                             WHERE id = ?3",
                            params![archived_bc, rp.updated_at, local_id],
                        )?;
                        changed.push(local_id.clone());
                        continue;
                    }

                    // Avoid pack_barcode uniqueness collision if another row holds it
                    let safe_pack_bc = match pack_barcode {
                        Some(ref pb) => {
                            let clash: Option<String> = tx
                                .query_row(
                                    "SELECT id FROM products WHERE pack_barcode = ?1 AND id != ?2 LIMIT 1",
                                    params![pb, local_id],
                                    |r| r.get(0),
                                )
                                .optional()?;
                            if clash.is_some() { None } else { Some(pb.clone()) }
                        }
                        None => None,
                    };

                    // SKU / weighed flag: a remote event that carries neither (Mobile catalog edit, old
                    // payload) must not wipe the local values; a clashing remote SKU never overrides either.
                    let (local_sku, local_weighed, local_unit_raw): (String, bool, String) = tx.query_row(
                        "SELECT sku, is_weighed, unit FROM products WHERE id = ?1",
                        params![local_id],
                        |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0, r.get(2)?)),
                    )?;
                    let local_unit = crate::weight::unit_of(local_weighed, &local_unit_raw);
                    let remote_sku = normalize_sku(&rp.sku).unwrap_or_default();
                    let remote_silent = remote_sku.is_empty() && !rp.is_weighed;
                    let (new_sku, mut new_weighed) = if remote_silent {
                        (local_sku, local_weighed)
                    } else {
                        let clash = !remote_sku.is_empty() && sku_taken_by(tx, &remote_sku, &local_id)?.is_some();
                        let sku = if remote_sku.is_empty() || clash { local_sku } else { remote_sku };
                        (sku, rp.is_weighed)
                    };
                    // An old payload (no `unit`) of a measured product keeps the local litr / metr.
                    let mut new_unit: &'static str = if !new_weighed {
                        "dona"
                    } else if rp.is_weighed && !remote_silent && !(rp.unit.trim().is_empty() && local_weighed) {
                        crate::weight::unit_of(true, &rp.unit)
                    } else if local_weighed {
                        local_unit
                    } else {
                        "kg"
                    };
                    // The unit never flips on a product that has stock or history (the numbers would change meaning).
                    if new_unit != local_unit && has_stock_or_history(tx, &local_id)? {
                        warnings.push(format!(
                            "{name}: o'lchov birligi (dona/kg/litr/metr) o'zgartirilmadi — tovarda qoldiq yoki tarix bor ({local_id})"
                        ));
                        new_weighed = local_weighed;
                        new_unit = local_unit;
                    }
                    // A weighed product that still has no code gets the next free number.
                    let new_sku = if new_weighed && new_sku.is_empty() { Self::next_weighed_sku(tx)? } else { new_sku };

                    let safe_pack_bc = if new_weighed { None } else { safe_pack_bc };
                    tx.execute(
                        "UPDATE products SET
                            name = ?1,
                            pack_barcode = ?2,
                            category = ?3,
                            pack_qty = ?4,
                            stock_qty = ?5,
                            min_stock_qty = ?6,
                            cost_price = ?7,
                            sale_price = ?8,
                            pack_sale_price = ?9,
                            is_marked = ?10,
                            is_active = ?11,
                            updated_at = ?12,
                            sku = ?14,
                            is_weighed = ?15,
                            unit = ?16,
                            min_qty = ?17,
                            max_qty = ?18
                         WHERE id = ?13",
                        params![
                            name,
                            safe_pack_bc,
                            if rp.category.trim().is_empty() { "Ichimliklar" } else { rp.category.trim() },
                            if new_weighed { 1 } else { rp.pack_qty.max(1) },
                            if overwrite_stock { rp.stock_qty.max(0) } else { local_stock },
                            rp.min_stock_qty.max(0),
                            rp.cost_price.max(0),
                            rp.sale_price.max(0),
                            if new_weighed { None } else { rp.pack_sale_price },
                            if rp.is_marked { 1 } else { 0 },
                            1,
                            rp.updated_at,
                            local_id,
                            new_sku,
                            if new_weighed { 1 } else { 0 },
                            new_unit,
                            rp.min_qty.max(0),
                            rp.max_qty.max(0),
                        ],
                    )?;
                    changed.push(local_id.clone());
                } else {
                    if !rp.is_active {
                        continue;
                    }
                    let safe_pack_bc = match pack_barcode {
                        Some(ref pb) => {
                            let clash: Option<String> = tx
                                .query_row(
                                    "SELECT id FROM products WHERE pack_barcode = ?1 LIMIT 1",
                                    params![pb],
                                    |r| r.get(0),
                                )
                                .optional()?;
                            if clash.is_some() { None } else { Some(pb.clone()) }
                        }
                        None => None,
                    };
                    let insert_id = if rp.id.trim().is_empty() { new_id() } else { rp.id.clone() };
                    let created_at = if rp.created_at.trim().is_empty() { now_iso() } else { rp.created_at.clone() };
                    let updated_at = if rp.updated_at.trim().is_empty() { created_at.clone() } else { rp.updated_at.clone() };

                    let new_sku = {
                        let s = normalize_sku(&rp.sku).unwrap_or_default();
                        let clash = !s.is_empty() && sku_taken_by(tx, &s, "")?.is_some();
                        let s = if clash { String::new() } else { s };
                        if s.is_empty() { Self::next_weighed_sku(tx)? } else { s }
                    };

                    let safe_pack_bc = if rp.is_weighed { None } else { safe_pack_bc };
                    tx.execute(
                        "INSERT INTO products (
                            id, name, barcode, pack_barcode, category, pack_qty, stock_qty,
                            min_stock_qty, cost_price, sale_price, pack_sale_price, is_marked,
                            is_active, created_at, updated_at, sku, is_weighed, unit, min_qty, max_qty
                         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)",
                        params![
                            insert_id,
                            name,
                            bc,
                            safe_pack_bc,
                            if rp.category.trim().is_empty() { "Ichimliklar" } else { rp.category.trim() },
                            if rp.is_weighed { 1 } else { rp.pack_qty.max(1) },
                            rp.stock_qty.max(0),
                            rp.min_stock_qty.max(0),
                            rp.cost_price.max(0),
                            rp.sale_price.max(0),
                            if rp.is_weighed { None } else { rp.pack_sale_price },
                            if rp.is_marked { 1 } else { 0 },
                            if rp.is_active { 1 } else { 0 },
                            created_at,
                            updated_at,
                            new_sku,
                            if rp.is_weighed { 1 } else { 0 },
                            crate::weight::unit_of(rp.is_weighed, &rp.unit),
                            rp.min_qty.max(0),
                            rp.max_qty.max(0),
                        ],
                    )?;
                    changed.push(insert_id.clone());
                }
            }

            Ok((changed, warnings))
        }
    }

    pub fn get_product_by_id(&self, id: &str) -> DbResult<Product> {
        self.with_conn(|conn| {
            let sql = format!("SELECT {PRODUCT_SELECT_COLS} FROM products WHERE id = ?1");
            conn.query_row(&sql, params![id], map_product_row)
                .optional()?
                .ok_or_else(|| DbError::NotFound(format!("Tovar topilmadi: {id}")))
        })
    }

    /// Exact lookup by unit barcode OR pack barcode (also detects which one matched).
    pub fn find_by_barcode(&self, code: &str) -> DbResult<Option<ScanMatch>> {
        let trimmed = code.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        self.with_conn(|conn| {
            let sql = format!(
                "SELECT {PRODUCT_SELECT_COLS} FROM products
                 WHERE is_active = 1 AND (barcode = ?1 OR pack_barcode = ?1)
                 LIMIT 1"
            );
            let found = conn
                .query_row(&sql, params![trimmed], map_product_row)
                .optional()?;
            Ok(found.map(|product| {
                let matched_pack_barcode = product
                    .pack_barcode
                    .as_deref()
                    .map(|pb| pb == trimmed)
                    .unwrap_or(false);
                ScanMatch {
                    product,
                    matched_pack_barcode,
                }
            }))
        })
    }

    /// Exact SKU lookup (case-insensitive) among active products.
    /// The next free numeric SKU (one above the highest numeric SKU in use, skipping taken ones) shown as the
    /// automatic "tartib raqami" of a new product. Never a reservation: the save re-checks uniqueness.
    pub fn next_free_sku(&self) -> DbResult<String> {
        self.with_conn(|conn| match next_auto_sku(conn) {
            Ok(v) => Ok(v),
            Err(DbError::Validation(_)) => Ok(String::new()),
            Err(e) => Err(e),
        })
    }

    pub fn find_by_sku(&self, code: &str) -> DbResult<Option<Product>> {
        let sku = code.trim();
        if sku.is_empty() {
            return Ok(None);
        }
        self.with_conn(|conn| {
            let sql = format!(
                "SELECT {PRODUCT_SELECT_COLS} FROM products
                 WHERE is_active = 1 AND sku <> '' AND (sku = ?1 COLLATE NOCASE OR sku = ?2) LIMIT 1"
            );
            Ok(conn.query_row(&sql, params![sku, canonical_sku(sku)], map_product_row).optional()?)
        })
    }

    /// Weighed product whose numeric SKU equals `plu` (scale labels carry the SKU as a zero-padded number, so SKU
    /// `12` and label `00012` match). Non-numeric SKUs never match.
    pub fn find_weighed_by_plu(&self, plu: u64) -> DbResult<Option<Product>> {
        self.with_conn(|conn| {
            let sql = format!(
                "SELECT {PRODUCT_SELECT_COLS} FROM products
                 WHERE is_active = 1 AND is_weighed = 1 AND unit = 'kg' AND sku <> '' ORDER BY created_at, id"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map([], map_product_row)?.collect::<Result<Vec<_>, _>>()?;
            Ok(rows.into_iter().find(|p| p.sku.trim().parse::<u64>() == Ok(plu)))
        })
    }

    /// Resolves a scanned / typed code the way the kassa does on Enter: a real barcode (unit or pack) always
    /// wins; only when no barcode matches and the code is short enough to be a SKU is it tried as a SKU.
    pub fn resolve_scanned_code(&self, code: &str) -> DbResult<Option<ScanMatch>> {
        if let Some(m) = self.find_by_barcode(code)? {
            return Ok(Some(m));
        }
        if looks_like_sku(code) {
            if let Some(product) = self.find_by_sku(code)? {
                return Ok(Some(ScanMatch { product, matched_pack_barcode: false }));
            }
        }
        Ok(None)
    }

    /// Product search for the kassa / Ombor. Ranking: exact barcode, then exact SKU, then name / SKU / barcode
    /// prefix matches (FTS5 relevance), with a substring fallback.
    pub fn search_products(
        &self,
        query: &str,
        filter: ProductFilter,
        category_filter: Option<&str>,
        limit: i64,
    ) -> DbResult<Vec<Product>> {
        let q = query.trim();
        let mut results = self.search_products_fts(query, filter, category_filter, limit)?;
        if q.is_empty() {
            return Ok(results);
        }
        let exact: Vec<Product> = self.with_conn(|conn| {
            let sql = format!(
                "SELECT {PRODUCT_SELECT_COLS} FROM products
                 WHERE is_active = 1
                   AND (barcode = ?1 OR pack_barcode = ?1 OR (sku <> '' AND sku = ?1 COLLATE NOCASE))
                 ORDER BY CASE WHEN barcode = ?1 OR pack_barcode = ?1 THEN 0 ELSE 1 END, name COLLATE NOCASE"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt
                .query_map(params![q], map_product_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })?;
        let cat = category_filter.unwrap_or("Ichimliklar");
        let exact: Vec<Product> = exact
            .into_iter()
            .filter(|p| match filter {
                ProductFilter::All => true,
                ProductFilter::LowStock => p.is_low_stock(),
                ProductFilter::OutOfStock => p.is_out_of_stock(),
                ProductFilter::Category => p.category == cat,
            })
            .collect();
        if !exact.is_empty() {
            results.retain(|p| !exact.iter().any(|e| e.id == p.id));
            let mut merged = exact;
            merged.extend(results);
            merged.truncate(limit.max(1) as usize);
            results = merged;
        }
        Ok(results)
    }

    /// Full-text search using SQLite FTS5, with prefix matching and LIKE fallback.
    fn search_products_fts(
        &self,
        query: &str,
        filter: ProductFilter,
        category_filter: Option<&str>,
        limit: i64,
    ) -> DbResult<Vec<Product>> {
        let q = query.trim();
        self.with_conn(|conn| {
            let mut results = Vec::new();
            if q.is_empty() {
                let mut sql = format!("SELECT {PRODUCT_SELECT_COLS} FROM products WHERE is_active = 1");
                match filter {
                    ProductFilter::All => {}
                    ProductFilter::LowStock => {
                        sql.push_str(" AND track_stock = 1 AND stock_qty > 0 AND stock_qty <= min_stock_qty");
                    }
                    ProductFilter::OutOfStock => {
                        sql.push_str(" AND track_stock = 1 AND stock_qty <= 0");
                    }
                    ProductFilter::Category => {
                        sql.push_str(" AND category = ?1");
                    }
                }
                let lim = limit.max(1);
                let rows = if filter == ProductFilter::Category {
                    sql.push_str(" ORDER BY name COLLATE NOCASE ASC LIMIT ?2");
                    let mut stmt = conn.prepare(&sql)?;
                    let cat = category_filter.unwrap_or("Ichimliklar");
                    let list = stmt
                        .query_map(params![cat, lim], map_product_row)?
                        .collect::<Result<Vec<_>, _>>()?;
                    list
                } else {
                    sql.push_str(" ORDER BY name COLLATE NOCASE ASC LIMIT ?1");
                    let mut stmt = conn.prepare(&sql)?;
                    let list = stmt
                        .query_map(params![lim], map_product_row)?
                        .collect::<Result<Vec<_>, _>>()?;
                    list
                };
                results = rows;
            } else {
                // Sanitize FTS5 query tokens with prefix *
                let fts_terms: Vec<String> = q
                    .split_whitespace()
                    .map(|t| t.replace('"', "").replace('*', ""))
                    .filter(|t| !t.is_empty())
                    .map(|t| format!("\"{t}\"*"))
                    .collect();

                let cat = category_filter.unwrap_or("Ichimliklar");

                if !fts_terms.is_empty() {
                    let fts_expr = fts_terms.join(" AND ");
                    let mut sql = String::from(
                        "SELECT p.id, p.name, p.barcode, p.pack_barcode, p.category,
                                p.pack_qty, p.stock_qty, p.min_stock_qty, p.cost_price,
                                p.sale_price, p.pack_sale_price, p.is_marked, p.is_active,
                                p.created_at, p.updated_at, p.sku, p.is_weighed, p.unit, p.min_qty, p.max_qty
                         FROM products p
                         JOIN products_fts f ON p.rowid = f.rowid
                         WHERE p.is_active = 1 AND products_fts MATCH ?1",
                    );
                    match filter {
                        ProductFilter::LowStock => {
                            sql.push_str(" AND p.track_stock = 1 AND p.stock_qty > 0 AND p.stock_qty <= p.min_stock_qty");
                        }
                        ProductFilter::OutOfStock => {
                            sql.push_str(" AND p.track_stock = 1 AND p.stock_qty <= 0");
                        }
                        ProductFilter::Category => {
                            sql.push_str(" AND p.category = ?2");
                        }
                        ProductFilter::All => {}
                    }
                    if filter == ProductFilter::Category {
                        sql.push_str(" ORDER BY bm25(products_fts) LIMIT ?3");
                        if let Ok(mut stmt) = conn.prepare(&sql) {
                            if let Ok(mapped) =
                                stmt.query_map(params![fts_expr, cat, limit.max(1)], map_product_row)
                            {
                                results = mapped.filter_map(|r| r.ok()).collect();
                            }
                        }
                    } else {
                        sql.push_str(" ORDER BY bm25(products_fts) LIMIT ?2");
                        if let Ok(mut stmt) = conn.prepare(&sql) {
                            if let Ok(mapped) =
                                stmt.query_map(params![fts_expr, limit.max(1)], map_product_row)
                            {
                                results = mapped.filter_map(|r| r.ok()).collect();
                            }
                        }
                    }
                }

                // Fallback substring LIKE if FTS5 found nothing (e.g., partial barcode middle digits)
                if results.is_empty() {
                    let like = format!(
                        "%{}%",
                        q.to_lowercase().replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
                    );
                    let mut sql = format!(
                        "SELECT {PRODUCT_SELECT_COLS} FROM products
                         WHERE is_active = 1
                           AND (lower(name) LIKE ?1 ESCAPE '\\' OR lower(sku) LIKE ?1 ESCAPE '\\' OR lower(barcode) LIKE ?1 ESCAPE '\\' OR lower(COALESCE(pack_barcode, '')) LIKE ?1 ESCAPE '\\')"
                    );
                    match filter {
                        ProductFilter::LowStock => {
                            sql.push_str(" AND track_stock = 1 AND stock_qty > 0 AND stock_qty <= min_stock_qty");
                        }
                        ProductFilter::OutOfStock => {
                            sql.push_str(" AND track_stock = 1 AND stock_qty <= 0");
                        }
                        ProductFilter::Category => {
                            sql.push_str(" AND category = ?2");
                        }
                        ProductFilter::All => {}
                    }
                    if filter == ProductFilter::Category {
                        sql.push_str(" ORDER BY name ASC LIMIT ?3");
                        let mut stmt = conn.prepare(&sql)?;
                        results = stmt
                            .query_map(params![like, cat, limit.max(1)], map_product_row)?
                            .collect::<Result<Vec<_>, _>>()?;
                    } else {
                        sql.push_str(" ORDER BY name ASC LIMIT ?2");
                        let mut stmt = conn.prepare(&sql)?;
                        results = stmt
                            .query_map(params![like, limit.max(1)], map_product_row)?
                            .collect::<Result<Vec<_>, _>>()?;
                    }
                }
            }
            Ok(results)
        })
    }
}

/// See [`Database::next_weighed_sku`]: the shared automatic SKU counter (all active products, numeric SKUs only).
pub(crate) fn next_auto_sku(conn: &rusqlite::Connection) -> DbResult<String> {
    let mut stmt = conn.prepare("SELECT sku FROM products WHERE is_active = 1 AND sku <> ''")?;
    let max_used = stmt
        .query_map([], |r| r.get::<_, String>(0))?
        .filter_map(|r| r.ok())
        .filter(|s| s.chars().all(|c| c.is_ascii_digit()))
        .filter_map(|s| s.parse::<u64>().ok())
        .max()
        .unwrap_or(0);
    let mut candidate = max_used.saturating_add(1).max(1);
    while candidate <= 999_999 {
        if sku_taken_by(conn, &candidate.to_string(), "")?.is_none() {
            return Ok(candidate.to_string());
        }
        candidate = candidate.saturating_add(1);
    }
    Err(DbError::Validation("Avtomatik SKU raqamlari tugadi (999999)".into()))
}
