use crate::db::{enqueue_outbox, enqueue_outbox_as, new_id, now_iso, Database, DbError, DbResult};
use crate::validation::{validate_entity_name, validate_uz_phone};
use chrono::{Datelike, NaiveDate};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

const SUPPLIER: crate::db::profile_sync::Party = crate::db::profile_sync::Party::Supplier;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Supplier {
    pub id: String,
    pub name: String,
    pub phone: String,
    pub notes: String,
    /// Signed balance in UZS:
    /// - `> 0`: Bizning qarzimiz (we owe supplier)
    /// - `< 0`: Avans / Boshqa pul (we overpaid / supplier owes us)
    /// - `== 0`: Hisob-kitob nol
    pub debt_uzs: i64,
    /// Optional payment deadline in `YYYY-MM-DD` format (empty if unset)
    #[serde(default)]
    pub deadline_at: String,
    #[serde(default)]
    pub last_tx_date: Option<String>,
    #[serde(default)]
    pub last_tx_type: Option<String>,
    #[serde(default)]
    pub last_tx_amount: Option<i64>,
    #[serde(default)]
    pub last_tx_balance_after: Option<i64>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SupplierTransaction {
    pub id: String,
    pub supplier_id: String,
    pub supplier_name: String,
    /// `'payment'` | `'debt'` | `'advance'` | `'intake'`
    pub tx_type: String,
    pub amount_uzs: i64,
    pub balance_after_uzs: i64,
    pub note: String,
    pub created_by: String,
    pub created_at: String,
}

/// Normalizes user-entered deadline strings (`DD.MM.YYYY`, `YYYY-MM-DD`, or empty) into `YYYY-MM-DD`.
pub fn normalize_deadline_date(raw: &str) -> DbResult<String> {
    let t = raw.trim();
    if t.is_empty() {
        return Ok(String::new());
    }
    let parsed = NaiveDate::parse_from_str(t, "%Y-%m-%d")
        .or_else(|_| NaiveDate::parse_from_str(t, "%d.%m.%Y"))
        .or_else(|_| NaiveDate::parse_from_str(t, "%d/%m/%Y"))
        .map_err(|_| {
            DbError::Validation(
                "Deadline sanasi noto'g'ri! Format: KK.OO.YYYY (masalan: 05.12.2026)".into(),
            )
        })?;
    if !(2020..=2100).contains(&parsed.year()) {
        return Err(DbError::Validation(
            "Deadline yili 2020 dan 2100 gacha bo'lishi kerak!".into(),
        ));
    }
    Ok(parsed.format("%Y-%m-%d").to_string())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IntakeInput {
    pub supplier_id: Option<String>,
    pub supplier_name: String,
    pub product_id: String,
    pub packs_qty: i64,
    pub units_qty: i64,
    /// If true, `entered_price` is 1 Blok cost price and auto-divides by `pack_qty`.
    /// If false, `entered_price` is 1 Dona cost price.
    pub entered_as_pack_cost: bool,
    pub entered_price: i64,
    pub paid_uzs: i64,
    pub notes: String,
    pub created_by: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StockIntakeRecord {
    pub id: String,
    pub supplier_id: Option<String>,
    pub supplier_name: String,
    pub product_id: String,
    pub product_name: String,
    #[serde(default)]
    pub barcode: String,
    pub packs_qty: i64,
    pub units_qty: i64,
    pub pack_qty: i64,
    pub total_base_qty: i64,
    pub unit_cost: i64,
    pub pack_cost: i64,
    pub total_cost: i64,
    pub paid_uzs: i64,
    pub debt_uzs: i64,
    pub notes: String,
    pub created_by: String,
    pub created_at: String,
    /// Weighed product: `total_base_qty`/`units_qty` are grams, costs per kg (omitted from the payload otherwise).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_weighed: bool,
    /// Unit of a measured product (`kg` / `litr` / `metr`), read from the product; never sent to the cloud.
    #[serde(default, skip_serializing)]
    pub unit: String,
    /// True when the supplier ledger line travels as its own `supplier_tx` event (always the case for desktop
    /// intakes); a receiver then must not book the debt from this event again. Omitted from the payload otherwise.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub supplier_tx_emitted: bool,
    /// Optional best-before date of this batch (`YYYY-MM-DD`). Old clients/servers ignore it; absent = no date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expiry_date: Option<String>,
    /// O'lcham / rang varianti that received the stock (module `variants`). Absent for every other intake.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WriteoffRecord {
    pub id: String,
    pub product_id: String,
    pub product_name: String,
    #[serde(default)]
    pub barcode: String,
    pub qty_base: i64,
    pub unit_cost: i64,
    pub total_loss: i64,
    pub reason: String,
    pub created_by: String,
    pub created_at: String,
}

/// Upper bounds for one intake line (dona) and one unit price (so'm).
pub(crate) const MAX_INTAKE_QTY: i64 = 100_000_000;
const MAX_INTAKE_PRICE: i64 = 10_000_000_000;

/// Queues a supplier ledger line for the other kassas. `delta_uzs` is the signed change of the supplier balance
/// (a fully paid intake line is 0), so the receiver never has to guess it from the type.
pub(crate) fn enqueue_supplier_tx(
    tx: &rusqlite::Connection,
    rec: &SupplierTransaction,
    delta_uzs: i64,
) -> DbResult<()> {
    let phone: String = tx
        .query_row("SELECT phone FROM suppliers WHERE id = ?1", params![rec.supplier_id], |r| r.get(0))
        .optional()?
        .unwrap_or_default();
    let mut payload = serde_json::to_value(rec)?;
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("supplier_phone".into(), serde_json::Value::from(phone));
        obj.insert("delta_uzs".into(), serde_json::Value::from(delta_uzs));
        obj.insert("kassa_no".into(), serde_json::Value::from(crate::db::remote::kassa_no_conn(tx)));
    }
    enqueue_outbox(tx, "supplier_tx", &rec.id, &payload)
}

/// `stock_intakes` history row (also written when an intake arrives from another kassa or a phone).
pub(crate) fn insert_intake_row(conn: &rusqlite::Connection, rec: &StockIntakeRecord) -> DbResult<()> {
    conn.execute(
        "INSERT INTO stock_intakes (
            id, supplier_id, supplier_name, product_id, product_name,
            packs_qty, units_qty, pack_qty, total_base_qty, unit_cost,
            pack_cost, total_cost, paid_uzs, debt_uzs, notes, created_by, created_at, expiry_date, variant_id
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
        params![
            rec.id,
            rec.supplier_id,
            rec.supplier_name,
            rec.product_id,
            rec.product_name,
            rec.packs_qty,
            rec.units_qty,
            rec.pack_qty,
            rec.total_base_qty,
            rec.unit_cost,
            rec.pack_cost,
            rec.total_cost,
            rec.paid_uzs,
            rec.debt_uzs,
            rec.notes,
            rec.created_by,
            rec.created_at,
            rec.expiry_date,
            rec.variant_id.clone().unwrap_or_default(),
        ],
    )?;
    Ok(())
}

/// Adds the received quantity and refreshes the purchase price. A stock-only change: `products.updated_at`
/// (the catalog conflict timestamp) is deliberately not touched.
pub(crate) fn apply_intake_stock(
    conn: &rusqlite::Connection,
    product_id: &str,
    total_base_qty: i64,
    unit_cost: i64,
) -> DbResult<()> {
    conn.execute(
        "UPDATE products
         SET stock_qty = stock_qty + ?1,
             cost_price = CASE WHEN ?2 > 0 THEN ?2 ELSE cost_price END
         WHERE id = ?3",
        params![total_base_qty, unit_cost, product_id],
    )?;
    Ok(())
}

pub(crate) struct LedgerEntry {
    pub tx_id: String,
    pub kind: &'static str,
    pub amount: i64,
    pub balance_after: i64,
    pub note: String,
}

/// Books the supplier side of an intake (debt added, ledger line written). Shared by the local path (which then
/// queues the `supplier_tx`) and the remote path (which never re-emits).
#[allow(clippy::too_many_arguments)]
pub(crate) fn book_supplier_ledger(
    conn: &rusqlite::Connection,
    supplier_id: &str,
    tx_id: &str,
    debt: i64,
    total_cost: i64,
    paid: i64,
    product_name: &str,
    created_by: &str,
    now: &str,
) -> DbResult<LedgerEntry> {
    let current_debt: i64 = conn.query_row(
        "SELECT debt_uzs FROM suppliers WHERE id = ?1",
        params![supplier_id],
        |r| r.get(0),
    )?;
    let new_debt = current_debt.saturating_add(debt);
    if debt > 0 {
        conn.execute(
            "UPDATE suppliers SET debt_uzs = ?1, updated_at = ?2 WHERE id = ?3",
            params![new_debt, now, supplier_id],
        )?;
    }
    let (kind, amount, note) = if debt > 0 {
        (
            "intake",
            debt,
            format!("Kirim: {} (Jami: {}, to'landi: {})", product_name, total_cost, paid),
        )
    } else {
        ("payment", paid.max(1), format!("Kirim to'liq to'landi: {}", product_name))
    };
    conn.execute(
        "INSERT INTO supplier_transactions (
            id, supplier_id, tx_type, amount_uzs, balance_after_uzs, note, created_by, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![tx_id, supplier_id, kind, amount, new_debt, note, created_by, now],
    )?;
    Ok(LedgerEntry { tx_id: tx_id.to_string(), kind, amount, balance_after: new_debt, note })
}

/// The cost math of one intake line: `(total_base_qty, unit_cost, pack_cost, total_cost)`.
/// `pq` is the pack size (1 for weighed goods, whose quantity is grams and price so'm per kg).
pub(crate) fn intake_line_costs(
    is_weighed: bool,
    pq: i64,
    packs: i64,
    units: i64,
    entered_as_pack_cost: bool,
    entered_price: i64,
) -> DbResult<(i64, i64, i64, i64)> {
    let total_base_qty = packs
        .checked_mul(pq)
        .and_then(|v| v.checked_add(units))
        .filter(|t| *t <= MAX_INTAKE_QTY)
        .ok_or_else(|| DbError::Validation("Kirim miqdori juda katta — raqamni tekshiring".into()))?;
    let (unit_cost, pack_cost, total_cost) = if is_weighed {
        let tc = crate::weight::weighed_amount(entered_price, total_base_qty)
            .ok_or_else(|| DbError::Validation("Kirim summasi juda katta — raqamni tekshiring".into()))?;
        (entered_price, entered_price, tc)
    } else if entered_as_pack_cost {
        let u = (entered_price.saturating_add(pq / 2)) / pq;
        let tc = packs.saturating_mul(entered_price).saturating_add(units.saturating_mul(u));
        (u, entered_price, tc)
    } else {
        (entered_price, entered_price.saturating_mul(pq), entered_price.saturating_mul(total_base_qty))
    };
    Ok((total_base_qty, unit_cost, pack_cost, total_cost))
}

/// Normalises an optional best-before date typed as `KK.OO.YYYY` / `YYYY-MM-DD`; empty = no date.
pub fn normalize_expiry_date(raw: &str) -> DbResult<Option<String>> {
    let t = raw.trim();
    if t.is_empty() {
        return Ok(None);
    }
    let parsed = NaiveDate::parse_from_str(t, "%Y-%m-%d")
        .or_else(|_| NaiveDate::parse_from_str(t, "%d.%m.%Y"))
        .or_else(|_| NaiveDate::parse_from_str(t, "%d/%m/%Y"))
        .map_err(|_| DbError::Validation("Yaroqlilik muddati noto'g'ri! Format: KK.OO.YYYY (masalan: 25.01.2027)".into()))?;
    if !(2020..=2100).contains(&parsed.year()) {
        return Err(DbError::Validation("Yaroqlilik muddati yili 2020 dan 2100 gacha bo'lishi kerak!".into()));
    }
    Ok(Some(parsed.format("%Y-%m-%d").to_string()))
}

/// How many days ahead a batch counts as "expiring soon" (the "Muddati yaqin" badge and the "Muddati N" chip).
pub const EXPIRY_SOON_DAYS: i64 = 30;

/// A product whose latest dated batch is about to expire (or already has).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpiringProduct {
    pub product_id: String,
    pub product_name: String,
    pub expiry_date: String,
    /// Days from today to the expiry date; negative = already expired.
    pub days_left: i64,
}

impl Database {
    pub fn create_supplier_with_deadline(
        &self,
        name: &str,
        phone: &str,
        notes: &str,
        initial_debt_uzs: i64,
        deadline_raw: &str,
    ) -> DbResult<Supplier> {
        let trimmed = validate_entity_name(name, "Ta'minotchi nomi", 2, 80)?;
        let clean_phone = validate_uz_phone(phone, false)?;
        let deadline = normalize_deadline_date(deadline_raw)?;
        let id = new_id();
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            if let Some(existing_name) = tx
                .query_row(
                    "SELECT name FROM suppliers WHERE lower(name) = lower(?1) LIMIT 1",
                    params![trimmed],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
            {
                return Err(DbError::Validation(format!(
                    "Bu ta'minotchi ro'yxatda allaqachon mavjud: {existing_name}"
                )));
            }
            if !clean_phone.is_empty() {
                if let Some(existing_name) = tx
                    .query_row(
                        "SELECT name FROM suppliers WHERE phone = ?1 LIMIT 1",
                        params![clean_phone],
                        |r| r.get::<_, String>(0),
                    )
                    .optional()?
                {
                    return Err(DbError::Validation(format!(
                        "Bu telefon raqami boshqa ta'minotchida band: {existing_name}"
                    )));
                }
            }
            tx.execute(
                "INSERT INTO suppliers (id, name, phone, notes, debt_uzs, deadline_at, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
                params![id, trimmed, clean_phone, notes.trim(), initial_debt_uzs, deadline, now],
            )?;
            crate::db::profile_sync::enqueue_party_upsert(&tx, SUPPLIER, &id, crate::db::profile_sync::PARTY_ALL, true)?;
            let mut last_date = None;
            let mut last_type = None;
            let mut last_amount = None;
            let mut last_after = None;
            if initial_debt_uzs != 0 {
                let tx_id = new_id();
                let kind = if initial_debt_uzs > 0 { "debt" } else { "advance" };
                let amt = initial_debt_uzs.abs();
                tx.execute(
                    "INSERT INTO supplier_transactions (
                        id, supplier_id, tx_type, amount_uzs, balance_after_uzs, note, created_by, created_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![
                        tx_id,
                        id,
                        kind,
                        amt,
                        initial_debt_uzs,
                        "Boshlang'ich qoldiq",
                        "Do'kon egasi",
                        now,
                    ],
                )?;
                enqueue_supplier_tx(
                    &tx,
                    &SupplierTransaction {
                        id: tx_id.clone(),
                        supplier_id: id.clone(),
                        supplier_name: trimmed.clone(),
                        tx_type: kind.to_string(),
                        amount_uzs: amt,
                        balance_after_uzs: initial_debt_uzs,
                        note: "Boshlang'ich qoldiq".to_string(),
                        created_by: "Do'kon egasi".to_string(),
                        created_at: now.clone(),
                    },
                    initial_debt_uzs,
                )?;
                last_date = Some(now.clone());
                last_type = Some(kind.to_string());
                last_amount = Some(amt);
                last_after = Some(initial_debt_uzs);
            }
            tx.commit()?;
            Ok(Supplier {
                id,
                name: trimmed,
                phone: clean_phone,
                notes: notes.trim().to_string(),
                debt_uzs: initial_debt_uzs,
                deadline_at: deadline,
                last_tx_date: last_date,
                last_tx_type: last_type,
                last_tx_amount: last_amount,
                last_tx_balance_after: last_after,
                created_at: now.clone(),
                updated_at: now,
            })
        })
    }

    pub fn ensure_supplier_by_name(&self, name: &str) -> DbResult<Option<String>> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let now = now_iso();
        self.with_conn(|conn| {
            let existing: Option<String> = conn
                .query_row(
                    "SELECT id FROM suppliers WHERE lower(name) = lower(?1) LIMIT 1",
                    params![trimmed],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(sid) = existing {
                return Ok(Some(sid));
            }
            let new_sup_id = new_id();
            let tx = conn.transaction()?;
            tx.execute(
                "INSERT INTO suppliers (id, name, phone, notes, debt_uzs, created_at, updated_at)
                 VALUES (?1, ?2, '', 'Mahsulot qo''shish orqali yaratilgan', 0, ?3, ?3)",
                params![new_sup_id, trimmed, now],
            )?;
            crate::db::profile_sync::enqueue_party_upsert(&tx, SUPPLIER, &new_sup_id, crate::db::profile_sync::PARTY_ALL, true)?;
            tx.commit()?;
            Ok(Some(new_sup_id))
        })
    }

    pub fn list_suppliers(&self) -> DbResult<Vec<Supplier>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT s.id, s.name, s.phone, s.notes, s.debt_uzs, s.deadline_at, s.created_at, s.updated_at,
                        lt.created_at, lt.tx_type, lt.amount_uzs, lt.balance_after_uzs
                 FROM suppliers s
                 LEFT JOIN supplier_transactions lt ON lt.id = (
                     SELECT st.id FROM supplier_transactions st
                     WHERE st.supplier_id = s.id
                     ORDER BY st.created_at DESC, st.rowid DESC
                     LIMIT 1
                 )
                 ORDER BY CASE WHEN s.debt_uzs > 0 THEN 0 WHEN s.debt_uzs < 0 THEN 1 ELSE 2 END,
                          s.debt_uzs DESC, s.name ASC",
            )?;
            let list = stmt
                .query_map([], |r| {
                    Ok(Supplier {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        phone: r.get(2)?,
                        notes: r.get(3)?,
                        debt_uzs: r.get(4)?,
                        deadline_at: r.get(5)?,
                        created_at: r.get(6)?,
                        updated_at: r.get(7)?,
                        last_tx_date: r.get(8)?,
                        last_tx_type: r.get(9)?,
                        last_tx_amount: r.get(10)?,
                        last_tx_balance_after: r.get(11)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(list)
        })
    }

    /// Records a supplier financial transfer (`payment`, `debt`, or `advance`),
    /// updates the supplier's running balance (`debt_uzs`) and optional deadline atomically,
    /// and logs exact post-transfer remaining balance (`balance_after_uzs`).
    pub fn record_supplier_transaction(
        &self,
        supplier_id: &str,
        tx_type: &str,
        amount_uzs: i64,
        deadline_raw: Option<&str>,
        note: &str,
        created_by: &str,
    ) -> DbResult<SupplierTransaction> {
        if amount_uzs <= 0 {
            return Err(DbError::Validation("O'tkazma summasi 0 dan katta bo'lishi kerak".into()));
        }
        let kind = match tx_type {
            "payment" | "debt" | "advance" => tx_type,
            _ => return Err(DbError::Validation("Noto'g'ri o'tkazma turi".into())),
        };
        let normalized_deadline = match deadline_raw {
            Some(raw) if !raw.trim().is_empty() => Some(normalize_deadline_date(raw)?),
            _ => None,
        };

        let tx_id = new_id();
        let now = now_iso();

        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let (supplier_name, old_debt, old_deadline): (String, i64, String) = tx
                .query_row(
                    "SELECT name, debt_uzs, deadline_at FROM suppliers WHERE id = ?1",
                    params![supplier_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?
                .ok_or_else(|| DbError::NotFound(format!("Ta'minotchi topilmadi: {supplier_id}")))?;

            let new_balance = match kind {
                "debt" => old_debt.saturating_add(amount_uzs),
                "payment" | "advance" => old_debt.saturating_sub(amount_uzs),
                _ => old_debt,
            };
            let delta = new_balance.saturating_sub(old_debt);

            let next_deadline = if let Some(ref dl) = normalized_deadline {
                dl.clone()
            } else if new_balance <= 0 {
                // Debt fully cleared or advance balance -> clear stale deadline automatically
                String::new()
            } else {
                old_deadline.clone()
            };

            tx.execute(
                "UPDATE suppliers SET debt_uzs = ?1, deadline_at = ?2, updated_at = ?3 WHERE id = ?4",
                params![new_balance, next_deadline, now, supplier_id],
            )?;
            if next_deadline != old_deadline {
                crate::db::profile_sync::enqueue_party_upsert(&tx, SUPPLIER, supplier_id, &["deadline_at"], false)?;
            }

            let clean_note = if note.trim().is_empty() {
                match kind {
                    "payment" => "Qarz to'lovi / o'tkazma".to_string(),
                    "advance" => "Avans / oldindan pul berildi".to_string(),
                    _ => "Yangi qarz / yuk".to_string(),
                }
            } else {
                note.trim().to_string()
            };

            tx.execute(
                "INSERT INTO supplier_transactions (
                    id, supplier_id, tx_type, amount_uzs, balance_after_uzs, note, created_by, created_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    tx_id,
                    supplier_id,
                    kind,
                    amount_uzs,
                    new_balance,
                    clean_note,
                    created_by,
                    now,
                ],
            )?;

            let record = SupplierTransaction {
                id: tx_id.clone(),
                supplier_id: supplier_id.to_string(),
                supplier_name,
                tx_type: kind.to_string(),
                amount_uzs,
                balance_after_uzs: new_balance,
                note: clean_note,
                created_by: created_by.to_string(),
                created_at: now,
            };

            enqueue_supplier_tx(&tx, &record, delta)?;
            tx.commit()?;
            Ok(record)
        })
    }

    pub fn update_supplier_deadline(&self, supplier_id: &str, deadline_raw: &str) -> DbResult<String> {
        let normalized = normalize_deadline_date(deadline_raw)?;
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let old: Option<String> = tx
                .query_row("SELECT deadline_at FROM suppliers WHERE id = ?1", params![supplier_id], |r| r.get(0))
                .optional()?;
            let Some(old) = old else {
                return Err(DbError::NotFound(format!("Ta'minotchi topilmadi: {supplier_id}")));
            };
            tx.execute(
                "UPDATE suppliers SET deadline_at = ?1, updated_at = ?2 WHERE id = ?3",
                params![normalized, now, supplier_id],
            )?;
            if old != normalized {
                crate::db::profile_sync::enqueue_party_upsert(&tx, SUPPLIER, supplier_id, &["deadline_at"], false)?;
            }
            tx.commit()?;
            Ok(normalized)
        })
    }

    pub fn list_supplier_transactions(
        &self,
        supplier_id: Option<&str>,
        limit: i64,
    ) -> DbResult<Vec<SupplierTransaction>> {
        self.with_conn(|conn| {
            let out = if let Some(sid) = supplier_id.filter(|s| !s.trim().is_empty()) {
                let mut stmt = conn.prepare(
                    "SELECT st.id, st.supplier_id, s.name, st.tx_type, st.amount_uzs,
                            st.balance_after_uzs, st.note, st.created_by, st.created_at
                     FROM supplier_transactions st
                     JOIN suppliers s ON s.id = st.supplier_id
                     WHERE st.supplier_id = ?1
                     ORDER BY st.created_at DESC, st.rowid DESC
                     LIMIT ?2",
                )?;
                let rows = stmt
                    .query_map(params![sid, limit.max(1)], |r| {
                        Ok(SupplierTransaction {
                            id: r.get(0)?,
                            supplier_id: r.get(1)?,
                            supplier_name: r.get(2)?,
                            tx_type: r.get(3)?,
                            amount_uzs: r.get(4)?,
                            balance_after_uzs: r.get(5)?,
                            note: r.get(6)?,
                            created_by: r.get(7)?,
                            created_at: r.get(8)?,
                        })
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                rows
            } else {
                let mut stmt = conn.prepare(
                    "SELECT st.id, st.supplier_id, s.name, st.tx_type, st.amount_uzs,
                            st.balance_after_uzs, st.note, st.created_by, st.created_at
                     FROM supplier_transactions st
                     JOIN suppliers s ON s.id = st.supplier_id
                     ORDER BY st.created_at DESC, st.rowid DESC
                     LIMIT ?1",
                )?;
                let rows = stmt
                    .query_map(params![limit.max(1)], |r| {
                        Ok(SupplierTransaction {
                            id: r.get(0)?,
                            supplier_id: r.get(1)?,
                            supplier_name: r.get(2)?,
                            tx_type: r.get(3)?,
                            amount_uzs: r.get(4)?,
                            balance_after_uzs: r.get(5)?,
                            note: r.get(6)?,
                            created_by: r.get(7)?,
                            created_at: r.get(8)?,
                        })
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                rows
            };
            Ok(out)
        })
    }

    /// Records a supplier intake (Kirim) with 2-way Blok/Dona cost math, updates stock & cost_price,
    /// updates supplier debt if partially paid, and writes to `sync_outbox` atomically.
    pub fn record_intake(&self, input: IntakeInput) -> DbResult<StockIntakeRecord> {
        self.record_intake_as(input, None)
    }

    /// Like [`Self::record_intake`]; `outbox_id` republishes the cloud event under a phone's original event id.
    pub fn record_intake_as(&self, input: IntakeInput, outbox_id: Option<&str>) -> DbResult<StockIntakeRecord> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let record = Self::record_intake_in(&tx, input, outbox_id)?;
            tx.commit()?;
            Ok(record)
        })
    }

    /// The whole intake inside a transaction owned by the caller (the LAN path commits it together with the
    /// "event processed" mark).
    pub(crate) fn record_intake_in(
        tx: &rusqlite::Connection,
        input: IntakeInput,
        outbox_id: Option<&str>,
    ) -> DbResult<StockIntakeRecord> {
        Self::record_intake_in_exp(tx, input, outbox_id, None)
    }

    /// [`Self::record_intake_in`] with the optional best-before date of the batch (already normalised).
    pub(crate) fn record_intake_in_exp(
        tx: &rusqlite::Connection,
        input: IntakeInput,
        outbox_id: Option<&str>,
        expiry_date: Option<String>,
    ) -> DbResult<StockIntakeRecord> {
        Self::record_intake_variant_in(tx, input, outbox_id, expiry_date, None)
    }

    /// [`Self::record_intake_in_exp`] for one O'lcham / rang varianti of the product (`variant_id`): the variant's
    /// stock grows together with the product's total, always in dona (no packs).
    pub(crate) fn record_intake_variant_in(
        tx: &rusqlite::Connection,
        input: IntakeInput,
        outbox_id: Option<&str>,
        expiry_date: Option<String>,
        variant_id: Option<&str>,
    ) -> DbResult<StockIntakeRecord> {
        let variant = match variant_id.map(str::trim).filter(|v| !v.is_empty()) {
            Some(vid) => Some(
                crate::db::variants::load_for_sale(tx, vid, &input.product_id)?
                    .ok_or_else(|| DbError::NotFound(format!("Faol variant topilmadi: {vid}")))?,
            ),
            None => None,
        };
        if input.packs_qty < 0 || input.units_qty < 0 {
            return Err(DbError::Validation("Kirim miqdori manfiy bo'lishi mumkin emas!".into()));
        }
        let packs = input.packs_qty;
        let units = input.units_qty;
        if packs == 0 && units == 0 {
            return Err(DbError::Validation("Kirim miqdori 0 dan katta bo'lishi kerak".into()));
        }
        // Sanity caps keep every product below i64::MAX (stock * price) and catch typing slips (extra zeros).
        if packs > MAX_INTAKE_QTY || units > MAX_INTAKE_QTY {
            return Err(DbError::Validation("Kirim miqdori juda katta — raqamni tekshiring".into()));
        }
        if input.entered_price > MAX_INTAKE_PRICE {
            return Err(DbError::Validation("Kelish narxi juda katta — raqamni tekshiring".into()));
        }
        if input.entered_price < 0 {
            return Err(DbError::Validation("Kelish narxi manfiy bo'lishi mumkin emas".into()));
        }
        if input.paid_uzs < 0 {
            return Err(DbError::Validation("To'langan summa manfiy bo'lishi mumkin emas".into()));
        }

        let id = new_id();
        let now = now_iso();

        let (product_name, product_barcode, pack_qty, is_weighed, unit_raw): (String, String, i64, bool, String) = tx
            .query_row(
                "SELECT name, barcode, pack_qty, is_weighed, unit FROM products WHERE id = ?1 AND is_active = 1",
                params![input.product_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3)? != 0, r.get(4)?)),
            )
            .optional()?
            .ok_or_else(|| DbError::NotFound(format!("Faol tovar topilmadi: {}", input.product_id)))?;
        if variant.is_some() && (is_weighed || packs > 0) {
            return Err(DbError::Validation("Variant kirimi faqat donada bo'ladi".into()));
        }
        let product_name = match &variant {
            Some(v) => crate::db::variants::variant_label(&product_name, &v.size, &v.color),
            None => product_name,
        };
        let product_barcode = match &variant {
            Some(v) if !v.barcode.is_empty() => v.barcode.clone(),
            _ => product_barcode,
        };

        // Weighed goods: quantity in grams (units_qty), pack_qty = 1, the price is always so'm per kg.
        let pq = if is_weighed { 1 } else { pack_qty.max(1) };
        let entered_as_pack_cost = input.entered_as_pack_cost && !is_weighed && variant.is_none();
        let (total_base_qty, unit_cost, pack_cost, total_cost) =
            intake_line_costs(is_weighed, pq, packs, units, entered_as_pack_cost, input.entered_price)?;
        if input.paid_uzs > total_cost {
            return Err(DbError::Validation(format!(
                "To'langan summa ({}) jami kirim summasidan ({}) katta bo'lishi mumkin emas!",
                crate::db::format_uzs(input.paid_uzs),
                crate::db::format_uzs(total_cost),
            )));
        }
        let paid = input.paid_uzs;
        let debt = total_cost - paid;
        let supplier_name = if input.supplier_name.trim().is_empty() {
            "Umumiy ta'minotchi".to_string()
        } else {
            input.supplier_name.trim().to_string()
        };

        // Resolve or auto-register supplier by name so `suppliers` and `debt_uzs` always stay in sync!
        let explicit_supplier = !input.supplier_name.trim().is_empty();
        let resolved_supplier_id: Option<String> = if let Some(sid) = input.supplier_id.clone() {
            // An explicit supplier must exist: otherwise the debt ledger would silently get nothing.
            let found: Option<String> = tx
                .query_row("SELECT id FROM suppliers WHERE id = ?1", params![sid], |r| r.get(0))
                .optional()?;
            Some(found.ok_or_else(|| DbError::NotFound(format!("Ta'minotchi topilmadi: {sid}")))?)
        } else {
            let existing: Option<String> = tx
                .query_row(
                    "SELECT id FROM suppliers WHERE lower(name) = lower(?1) LIMIT 1",
                    params![supplier_name],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(sid) = existing {
                Some(sid)
            } else if explicit_supplier || debt > 0 {
                let new_sup_id = new_id();
                tx.execute(
                    "INSERT INTO suppliers (id, name, phone, notes, debt_uzs, created_at, updated_at)
                     VALUES (?1, ?2, '', 'Kirim orqali yaratilgan', 0, ?3, ?3)",
                    params![new_sup_id, supplier_name, now],
                )?;
                crate::db::profile_sync::enqueue_party_upsert(&tx, SUPPLIER, &new_sup_id, crate::db::profile_sync::PARTY_ALL, true)?;
                Some(new_sup_id)
            } else {
                None
            }
        };

        let record = StockIntakeRecord {
            id: id.clone(),
            supplier_id: resolved_supplier_id.clone(),
            supplier_name,
            product_id: input.product_id,
            product_name: product_name.clone(),
            barcode: product_barcode,
            packs_qty: packs,
            units_qty: units,
            pack_qty: pq,
            total_base_qty,
            unit_cost,
            pack_cost,
            total_cost,
            paid_uzs: paid,
            debt_uzs: debt,
            notes: input.notes.trim().to_string(),
            created_by: input.created_by.clone(),
            created_at: now.clone(),
            is_weighed,
            unit: if is_weighed { crate::weight::unit_of(true, &unit_raw).to_string() } else { String::new() },
            // Receivers must not book the debt again from this event: the supplier_tx below carries it.
            supplier_tx_emitted: resolved_supplier_id.is_some() && total_cost > 0,
            expiry_date,
            variant_id: variant.as_ref().map(|v| v.id.clone()),
        };
        insert_intake_row(tx, &record)?;
        apply_intake_stock(tx, &record.product_id, total_base_qty, unit_cost)?;
        if let Some(v) = &variant {
            crate::db::variants::add_variant_stock(tx, &v.id, total_base_qty)?;
        }

        if let Some(sup_id) = &resolved_supplier_id {
            if total_cost > 0 {
                let entry = book_supplier_ledger(
                    tx, sup_id, &new_id(), debt, total_cost, paid, &product_name, &input.created_by, &now,
                )?;
                let sup_name: String = tx.query_row(
                    "SELECT name FROM suppliers WHERE id = ?1",
                    params![sup_id],
                    |r| r.get(0),
                )?;
                // A fully paid intake is only a ledger line (balance unchanged); a debt intake adds `debt`.
                enqueue_supplier_tx(
                    tx,
                    &SupplierTransaction {
                        id: entry.tx_id.clone(),
                        supplier_id: sup_id.clone(),
                        supplier_name: sup_name,
                        tx_type: entry.kind.to_string(),
                        amount_uzs: entry.amount,
                        balance_after_uzs: entry.balance_after,
                        note: entry.note.clone(),
                        created_by: input.created_by.clone(),
                        created_at: now.clone(),
                    },
                    if debt > 0 { debt } else { 0 },
                )?;
            }
        }

        match outbox_id {
            Some(oid) => {
                enqueue_outbox_as(tx, oid, "stock_intake", &record.id, &record)?;
            }
            None => enqueue_outbox(tx, "stock_intake", &record.id, &record)?,
        }
        Ok(record)
    }

    /// Records a stock writeoff (Chiqim / Spisaniye).
    pub fn record_writeoff(
        &self,
        product_id: &str,
        qty_base: i64,
        reason: &str,
        created_by: &str,
    ) -> DbResult<WriteoffRecord> {
        self.record_writeoff_as(product_id, qty_base, reason, created_by, None)
    }

    /// Like [`Self::record_writeoff`]; `outbox_id` republishes under a phone's original event id.
    pub fn record_writeoff_as(
        &self,
        product_id: &str,
        qty_base: i64,
        reason: &str,
        created_by: &str,
        outbox_id: Option<&str>,
    ) -> DbResult<WriteoffRecord> {
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let rec = Self::record_writeoff_in(&tx, product_id, qty_base, reason, created_by, outbox_id)?;
            tx.commit()?;
            Ok(rec)
        })
    }

    /// Writeoff inside a transaction owned by the caller. Validated against THIS kassa's stock.
    pub(crate) fn record_writeoff_in(
        tx: &rusqlite::Connection,
        product_id: &str,
        qty_base: i64,
        reason: &str,
        created_by: &str,
        outbox_id: Option<&str>,
    ) -> DbResult<WriteoffRecord> {
        if qty_base <= 0 {
            return Err(DbError::Validation("Spisaniye miqdori 0 dan katta bo'lishi kerak".into()));
        }
        let id = new_id();
        let now = now_iso();

        {
            let (product_name, product_barcode, unit_cost, stock_qty, is_weighed, unit_raw): (String, String, i64, i64, bool, String) = tx
                .query_row(
                    "SELECT name, barcode, cost_price, stock_qty, is_weighed, unit FROM products WHERE id = ?1 AND is_active = 1",
                    params![product_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get::<_, i64>(4)? != 0, r.get(5)?)),
                )
                .optional()?
                .ok_or_else(|| DbError::NotFound(format!("Faol tovar topilmadi: {product_id}")))?;

            let unit_code = crate::weight::unit_of(is_weighed, &unit_raw);
            if stock_qty <= 0 {
                return Err(DbError::Validation(format!(
                    "Omborda qoldiq qolmagan: {product_name} (0 {unit_code})"
                )));
            }
            if qty_base > stock_qty {
                let fmt = |q: i64| if is_weighed { crate::weight::format_qty_stock(q, unit_code) } else { format!("{q} dona") };
                return Err(DbError::Validation(format!(
                    "Omborda yetarli qoldiq yo'q: {product_name} (omborda: {}, spisaniye: {})",
                    fmt(stock_qty),
                    fmt(qty_base)
                )));
            }

            let total_loss = crate::weight::line_amount(is_weighed, unit_cost, qty_base)
                .ok_or_else(|| DbError::Validation("Spisaniye summasi juda katta".into()))?;
            let reason_clean = if reason.trim().is_empty() {
                "Yaroqsiz / singan".to_string()
            } else {
                reason.trim().to_string()
            };

            tx.execute(
                "INSERT INTO stock_writeoffs (
                    id, product_id, product_name, qty_base, unit_cost,
                    total_loss, reason, created_by, created_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    id,
                    product_id,
                    product_name,
                    qty_base,
                    unit_cost,
                    total_loss,
                    reason_clean,
                    created_by,
                    now,
                ],
            )?;

            tx.execute(
                "UPDATE products SET stock_qty = stock_qty - ?1 WHERE id = ?2",
                params![qty_base, product_id],
            )?;

            let rec = WriteoffRecord {
                id: id.clone(),
                product_id: product_id.to_string(),
                product_name,
                barcode: product_barcode,
                qty_base,
                unit_cost,
                total_loss,
                reason: reason_clean,
                created_by: created_by.to_string(),
                created_at: now,
            };
            match outbox_id {
                Some(oid) => {
                    enqueue_outbox_as(tx, oid, "writeoff", &rec.id, &rec)?;
                }
                None => enqueue_outbox(tx, "writeoff", &rec.id, &rec)?,
            }
            Ok(rec)
        }
    }

    pub fn list_recent_intakes(&self, limit: i64) -> DbResult<Vec<StockIntakeRecord>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT si.id, si.supplier_id, si.supplier_name, si.product_id, si.product_name,
                        COALESCE(p.barcode, ''), si.packs_qty, si.units_qty, si.pack_qty,
                        si.total_base_qty, si.unit_cost, si.pack_cost, si.total_cost,
                        si.paid_uzs, si.debt_uzs, si.notes, si.created_by, si.created_at,
                        COALESCE(p.is_weighed, 0), si.expiry_date, COALESCE(p.unit, '')
                 FROM stock_intakes si
                 LEFT JOIN products p ON p.id = si.product_id
                 ORDER BY si.created_at DESC LIMIT ?1",
            )?;
            let list = stmt
                .query_map(params![limit.max(1)], |r| {
                    Ok(StockIntakeRecord {
                        id: r.get(0)?,
                        supplier_id: r.get(1)?,
                        supplier_name: r.get(2)?,
                        product_id: r.get(3)?,
                        product_name: r.get(4)?,
                        barcode: r.get(5)?,
                        packs_qty: r.get(6)?,
                        units_qty: r.get(7)?,
                        pack_qty: r.get(8)?,
                        total_base_qty: r.get(9)?,
                        unit_cost: r.get(10)?,
                        pack_cost: r.get(11)?,
                        total_cost: r.get(12)?,
                        paid_uzs: r.get(13)?,
                        debt_uzs: r.get(14)?,
                        notes: r.get(15)?,
                        created_by: r.get(16)?,
                        created_at: r.get(17)?,
                        is_weighed: r.get::<_, i64>(18)? != 0,
                        unit: r.get(20)?,
                        supplier_tx_emitted: false,
                        expiry_date: r.get::<_, Option<String>>(19)?.filter(|d| !d.is_empty()),
                        variant_id: None,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(list)
        })
    }

    /// Records a whole partiya (several products from one supplier) in ONE transaction: all lines or none.
    /// `total_paid` is the single payment of the delivery; it is spread over the lines in order (each line takes
    /// at most its own total), so the rest becomes supplier debt. Each line may carry its own best-before date.
    pub fn record_intake_batch(
        &self,
        lines: Vec<(IntakeInput, Option<String>)>,
        total_paid: i64,
    ) -> DbResult<Vec<StockIntakeRecord>> {
        if lines.is_empty() {
            return Err(DbError::Validation("Partiya bo'sh: avval tovar qo'shing".into()));
        }
        if total_paid < 0 {
            return Err(DbError::Validation("To'langan summa manfiy bo'lishi mumkin emas!".into()));
        }
        self.with_conn(|conn| {
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            // First pass: the total of every line, to refuse an overpayment before anything is written.
            let mut totals = Vec::with_capacity(lines.len());
            for (input, _) in &lines {
                let (pack_qty, is_weighed): (i64, bool) = tx
                    .query_row(
                        "SELECT pack_qty, is_weighed FROM products WHERE id = ?1 AND is_active = 1",
                        params![input.product_id],
                        |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0)),
                    )
                    .optional()?
                    .ok_or_else(|| DbError::NotFound(format!("Faol tovar topilmadi: {}", input.product_id)))?;
                let pq = if is_weighed { 1 } else { pack_qty.max(1) };
                let (_, _, _, total) = intake_line_costs(
                    is_weighed,
                    pq,
                    input.packs_qty,
                    input.units_qty,
                    input.entered_as_pack_cost && !is_weighed,
                    input.entered_price,
                )?;
                totals.push(total);
            }
            let grand: i64 = totals.iter().fold(0i64, |a, t| a.saturating_add(*t));
            if total_paid > grand {
                return Err(DbError::Validation(format!(
                    "To'langan summa ({}) partiya jamidan ({}) katta bo'lishi mumkin emas!",
                    crate::db::format_uzs(total_paid),
                    crate::db::format_uzs(grand),
                )));
            }
            let mut left = total_paid;
            let mut out = Vec::with_capacity(lines.len());
            for ((mut input, expiry), total) in lines.into_iter().zip(totals) {
                let take = left.min(total);
                left -= take;
                input.paid_uzs = take;
                out.push(Self::record_intake_in_exp(&tx, input, None, expiry)?);
            }
            tx.commit()?;
            Ok(out)
        })
    }

    /// Products in stock whose most recent dated batch expires within `days` days from today (already expired
    /// ones included, `days_left` negative). Soonest first. Batches are not tracked per piece, so the latest
    /// dated delivery stands for what is on the shelf.
    pub fn expiring_products(&self, days: i64) -> DbResult<Vec<ExpiringProduct>> {
        self.expiring_products_on(days, chrono::Local::now().date_naive())
    }

    /// [`Self::expiring_products`] relative to a given `today` (testable).
    pub fn expiring_products_on(&self, days: i64, today: NaiveDate) -> DbResult<Vec<ExpiringProduct>> {
        self.with_conn(|conn| Ok(expiring_products_conn(conn, days, today)?))
    }

    /// Number of products for the "Muddati N" chip.
    pub fn expiring_count(&self, days: i64) -> DbResult<i64> {
        Ok(self.expiring_products(days)?.len() as i64)
    }

    /// Latest best-before date of a product's deliveries, if any (shown next to the product in Kirim).
    pub fn latest_expiry_of(&self, product_id: &str) -> DbResult<Option<String>> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT expiry_date FROM stock_intakes
                     WHERE product_id = ?1 AND expiry_date IS NOT NULL AND expiry_date <> ''
                     ORDER BY created_at DESC, id DESC LIMIT 1",
                    params![product_id],
                    |r| r.get::<_, String>(0),
                )
                .optional()?)
        })
    }

    /// Local-only product form details: kind of pack (Blok/Quti/Pachka) and the usual supplier.
    pub fn product_form_meta(&self, product_id: &str) -> DbResult<(String, String)> {
        self.with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT pack_kind, default_supplier FROM products WHERE id = ?1",
                    params![product_id],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                )
                .optional()?
                .unwrap_or_else(|| ("Blok".to_string(), String::new())))
        })
    }

    /// Stores the local-only product form details (does not touch `updated_at`, nothing is synced).
    pub fn set_product_form_meta(&self, product_id: &str, pack_kind: &str, default_supplier: &str) -> DbResult<()> {
        let kind = match pack_kind.trim() {
            "Quti" => "Quti",
            "Pachka" => "Pachka",
            _ => "Blok",
        };
        self.with_conn(|conn| {
            conn.execute(
                "UPDATE products SET pack_kind = ?1, default_supplier = ?2 WHERE id = ?3",
                params![kind, default_supplier.trim(), product_id],
            )?;
            Ok(())
        })
    }

    /// Distinct categories in use (for the category chips), most used first.
    pub fn list_categories(&self) -> DbResult<Vec<String>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT category FROM products WHERE is_active = 1 AND category <> ''
                 GROUP BY category ORDER BY COUNT(*) DESC, category ASC",
            )?;
            let list = stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
            Ok(list)
        })
    }
}

/// The query behind [`Database::expiring_products_on`], usable inside a connection the caller already holds.
pub(crate) fn expiring_products_conn(conn: &rusqlite::Connection, days: i64, today: NaiveDate) -> rusqlite::Result<Vec<ExpiringProduct>> {
    let limit = today + chrono::Duration::days(days.max(0));
    let mut stmt = conn.prepare(
        "SELECT p.id, p.name, si.expiry_date
         FROM products p
         JOIN stock_intakes si ON si.id = (
             SELECT s2.id FROM stock_intakes s2
             WHERE s2.product_id = p.id AND s2.expiry_date IS NOT NULL AND s2.expiry_date <> ''
             ORDER BY s2.created_at DESC, s2.id DESC LIMIT 1)
         WHERE p.is_active = 1 AND p.stock_qty > 0
         ORDER BY si.expiry_date ASC, p.name ASC",
    )?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut out = Vec::new();
    for (id, name, date) in rows {
        let Ok(d) = NaiveDate::parse_from_str(&date, "%Y-%m-%d") else { continue };
        if d <= limit {
            out.push(ExpiringProduct { product_id: id, product_name: name, expiry_date: date, days_left: (d - today).num_days() });
        }
    }
    Ok(out)
}
