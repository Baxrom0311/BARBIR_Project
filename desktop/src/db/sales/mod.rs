mod checkout;
mod exchange;
mod queries;
mod refund;

pub use exchange::{exchange_difference, prorated_refund, ExchangeInput, ExchangeResult};

use crate::db::{enqueue_outbox, new_id, now_iso, Database, DbError, DbResult};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PaymentMethod {
    Cash,
    Card,
    Debt,
}

impl PaymentMethod {
    pub fn as_str(&self) -> &'static str {
        match self {
            PaymentMethod::Cash => "cash",
            PaymentMethod::Card => "card",
            PaymentMethod::Debt => "debt",
        }
    }

    pub fn label_uz(&self) -> &'static str {
        match self {
            PaymentMethod::Cash => "Naqd",
            PaymentMethod::Card => "Karta/QR",
            PaymentMethod::Debt => "Nasiya",
        }
    }

    pub fn from_index(idx: i32) -> Self {
        match idx {
            1 => PaymentMethod::Card,
            2 => PaymentMethod::Debt,
            _ => PaymentMethod::Cash,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Shift {
    pub id: String,
    pub shift_number: i64,
    pub cashier_name: String,
    pub opened_at: String,
    pub closed_at: Option<String>,
    pub opening_cash: i64,
    pub expected_cash: i64,
    pub actual_cash: Option<i64>,
    pub cash_diff: Option<i64>,
    pub total_cash_sales: i64,
    pub total_card_sales: i64,
    pub total_debt_sales: i64,
    pub total_refunds: i64,
    pub total_sales_count: i64,
    pub net_profit: i64,
    pub status: String,
    /// Owner of the shift (empty for shifts opened before staff accounts existed).
    #[serde(default)]
    pub staff_id: String,
    /// Who pressed "close" (name). Differs from `cashier_name` when another cashier or the owner closed it.
    #[serde(default)]
    pub closed_by: String,
    /// `normal` (the owner of the shift), `by_other` (another cashier) or `forced` (the shop owner).
    #[serde(default)]
    pub close_kind: String,
    /// `false` when nobody counted the drawer: `actual_cash` then just repeats the expected amount.
    #[serde(default = "default_true")]
    pub counted: bool,
    /// `none` (old shift) / `pending` (closed, cash not handed over yet) / `accepted` (the owner took it).
    #[serde(default)]
    pub handover_status: String,
    #[serde(default)]
    pub handover_cash: Option<i64>,
    /// The kassa that ran the shift (stored when the shift is opened; 0 only for rows that predate the column).
    #[serde(default)]
    pub kassa_no: i64,
    /// Why the counted cash differs from the expected cash (written by the cashier when closing).
    #[serde(default)]
    pub cash_diff_reason: String,
}

fn default_true() -> bool {
    true
}

/// Column list that [`shift_from_row`] reads, in order.
pub(crate) const SHIFT_COLS: &str = "id, shift_number, cashier_name, opened_at, closed_at,
    opening_cash, expected_cash, actual_cash, cash_diff,
    total_cash_sales, total_card_sales, total_debt_sales,
    total_refunds, total_sales_count, net_profit, status,
    staff_id, closed_by, close_kind, counted, handover_status, handover_cash,
    cash_diff_reason, kassa_no";

pub(crate) fn shift_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Shift> {
    Ok(Shift {
        id: row.get(0)?,
        shift_number: row.get(1)?,
        cashier_name: row.get(2)?,
        opened_at: row.get(3)?,
        closed_at: row.get(4)?,
        opening_cash: row.get(5)?,
        expected_cash: row.get(6)?,
        actual_cash: row.get(7)?,
        cash_diff: row.get(8)?,
        total_cash_sales: row.get(9)?,
        total_card_sales: row.get(10)?,
        total_debt_sales: row.get(11)?,
        total_refunds: row.get(12)?,
        total_sales_count: row.get(13)?,
        net_profit: row.get(14)?,
        status: row.get(15)?,
        staff_id: row.get(16)?,
        closed_by: row.get(17)?,
        close_kind: row.get(18)?,
        counted: row.get::<_, i64>(19)? != 0,
        handover_status: row.get(20)?,
        handover_cash: row.get(21)?,
        kassa_no: row.get(23)?,
        cash_diff_reason: row.get(22)?,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckoutItemInput {
    pub product_id: String,
    pub sold_as_pack: bool,
    pub input_qty: i64,
    pub marking_code: Option<String>,
    /// O'lcham / rang varianti (`product_variants.id`): the line sells that variant (its price, stock, barcode).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant_id: Option<String>,
}

/// Clothing extras of a sale line. Every field is omitted from the sync payload when empty, so grocery sale
/// payloads are unchanged.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaleItemExtra {
    /// The variant sold (`product_variants.id`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant_id: Option<String>,
    /// `M · Qora` (the product name of the line already carries the full label).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub variant_label: String,
    /// Mavsumiy chegirma of this line in so'm, ALREADY subtracted from `line_total`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub discount_uzs: i64,
    /// Name of the discount rule (printed on the receipt).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub discount_name: String,
}

fn is_zero(v: &i64) -> bool {
    *v == 0
}

/// Split payment entered at the till: `cash_tendered` is the cash handed over (may exceed what is owed in cash;
/// the difference is the change), `card` and `debt` (nasiya) are exact amounts. Cash owed = total - card - debt.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaymentSplit {
    pub cash_tendered: i64,
    pub card: i64,
    pub debt: i64,
}

/// What a sale/refund settles into: the three amounts always add up to the receipt total (negative for refunds).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedPayment {
    pub cash: i64,
    pub card: i64,
    pub debt: i64,
    /// Money received now (cash tendered + card), debt excluded.
    pub paid: i64,
    pub change: i64,
}

impl ResolvedPayment {
    /// The legacy single `payment_method` column: the method carrying the largest amount (ties: cash, card, debt).
    pub fn dominant(&self) -> PaymentMethod {
        let (c, k, d) = (self.cash.abs(), self.card.abs(), self.debt.abs());
        if c >= k && c >= d {
            PaymentMethod::Cash
        } else if k >= d {
            PaymentMethod::Card
        } else {
            PaymentMethod::Debt
        }
    }
}

/// Pure payment rules of a checkout (unit-tested). Without a split the old single-method rules apply unchanged.
pub fn resolve_payment(
    total: i64,
    method: PaymentMethod,
    paid_input: i64,
    split: Option<PaymentSplit>,
) -> DbResult<ResolvedPayment> {
    use crate::db::format_uzs as f;
    if let Some(sp) = split {
        if sp.cash_tendered < 0 || sp.card < 0 || sp.debt < 0 {
            return Err(DbError::Validation("To'lov summasi manfiy bo'lishi mumkin emas".into()));
        }
        let non_cash = sp.card.checked_add(sp.debt).ok_or_else(|| DbError::Validation("Summa juda katta".into()))?;
        if non_cash > total {
            return Err(DbError::Validation(format!(
                "Karta + nasiya ({} so'm) jami summadan ({} so'm) oshib ketdi",
                f(non_cash),
                f(total)
            )));
        }
        let cash_owed = total - non_cash;
        // 0 tendered = exact cash (same convention as the single-method path).
        let tendered = if sp.cash_tendered == 0 { cash_owed } else { sp.cash_tendered };
        if tendered < cash_owed {
            return Err(DbError::Validation(format!(
                "Naqd summa yetarli emas! Naqd to'lanishi kerak: {} so'm, kiritildi: {} so'm",
                f(cash_owed),
                f(tendered)
            )));
        }
        return Ok(ResolvedPayment {
            cash: cash_owed,
            card: sp.card,
            debt: sp.debt,
            paid: tendered + sp.card,
            change: tendered - cash_owed,
        });
    }
    match method {
        PaymentMethod::Cash => {
            if paid_input > 0 && paid_input < total {
                return Err(DbError::Validation(format!(
                    "Naqd to'lov summasi yetarli emas! Jami: {} so'm, kiritildi: {} so'm",
                    f(total),
                    f(paid_input),
                )));
            }
            let paid = if paid_input == 0 { total } else { paid_input };
            Ok(ResolvedPayment { cash: total, card: 0, debt: 0, paid, change: paid - total })
        }
        PaymentMethod::Card => Ok(ResolvedPayment { cash: 0, card: total, debt: 0, paid: total, change: 0 }),
        PaymentMethod::Debt => Ok(ResolvedPayment { cash: 0, card: 0, debt: total, paid: 0, change: 0 }),
    }
}

/// How the cashier hands the money back on a refund. Sums to the refunded total; `debt` reduces the customer's
/// nasiya (only possible when the original sale had a nasiya part).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefundSplit {
    pub cash: i64,
    pub card: i64,
    pub debt: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CheckoutInput {
    /// Split payment from the keypad; `None` = the single `payment_method` rules.
    #[serde(default)]
    pub split: Option<PaymentSplit>,
    pub shift_id: String,
    pub cashier_name: String,
    pub payment_method: PaymentMethod,
    pub customer_name: String,
    #[serde(default)]
    pub customer_phone: String,
    pub discount_uzs: i64,
    pub paid_uzs: i64,
    pub items: Vec<CheckoutItemInput>,
    /// Cafe / fast-food order (order type, notes, service charge). `None` for shops: nothing changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cafe: Option<crate::cafe::CafeOrderMeta>,
    /// Wholesale price list the receipt is rung up at (`wholesale` module). "" = Chakana (retail tiers still apply
    /// while the module is on); prices are resolved inside the checkout transaction (`crate::wholesale`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub price_list_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SaleItemRecord {
    pub id: String,
    pub sale_id: String,
    pub product_id: String,
    pub product_name: String,
    pub barcode: String,
    pub sold_as_pack: bool,
    pub pack_qty: i64,
    pub input_qty: i64,
    pub base_qty: i64,
    pub unit_price: i64,
    pub unit_cost: i64,
    pub line_total: i64,
    pub line_profit: i64,
    pub marking_code: Option<String>,
    /// Weighed line: `base_qty`/`input_qty` are grams, `unit_price`/`unit_cost` are per kg. Only sent to the cloud
    /// when true, so payloads of ordinary sales are unchanged.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_weighed: bool,
    /// Unit of a measured line (`kg` / `litr` / `metr`); read from the product, never sent to the cloud.
    /// Empty for dona lines (and for a weighed line of an old payload: kg).
    #[serde(default, skip_serializing)]
    pub unit: String,
    /// Variant / seasonal discount of the line (flattened into the payload, all keys optional).
    #[serde(flatten)]
    pub extra: SaleItemExtra,
}

impl SaleItemRecord {
    /// `dona`, `kg`, `litr` or `metr`.
    pub fn unit_code(&self) -> &'static str {
        crate::weight::unit_of(self.is_weighed, &self.unit)
    }

    /// Quantity as printed on receipts: `3 dona`, `2 bl(6)` or `1,250 kg` / `1,250 litr` for measured lines.
    pub fn qty_label(&self) -> String {
        if self.is_weighed {
            crate::weight::format_qty_receipt(self.input_qty, self.unit_code())
        } else if self.sold_as_pack {
            format!("{} bl({})", self.input_qty, self.pack_qty)
        } else {
            format!("{} dona", self.input_qty)
        }
    }

    /// `1,250 kg x 12 000` style line used by the on-screen preview and the printer.
    pub fn qty_price_label(&self) -> String {
        format!("{} x {}", self.qty_label(), crate::db::format_uzs(self.unit_price))
    }

    /// `Chegirma (Yozgi): -24 000` for a line with a seasonal discount (refund lines show it positive).
    pub fn discount_label(&self) -> Option<String> {
        let d = self.extra.discount_uzs;
        if d == 0 {
            return None;
        }
        let name = self.extra.discount_name.trim();
        let sign = if d > 0 { "-" } else { "+" };
        Some(if name.is_empty() {
            format!("Chegirma: {sign}{}", crate::db::format_uzs(d.abs()))
        } else {
            format!("Chegirma ({name}): {sign}{}", crate::db::format_uzs(d.abs()))
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SaleRecord {
    pub id: String,
    pub receipt_number: i64,
    pub shift_id: String,
    pub cashier_name: String,
    pub payment_method: PaymentMethod,
    pub customer_name: String,
    pub subtotal_uzs: i64,
    pub discount_uzs: i64,
    pub total_uzs: i64,
    pub paid_uzs: i64,
    pub change_uzs: i64,
    /// Settlement split (they add up to `total_uzs`; all negative on a refund). Old payloads without these
    /// fields deserialize to 0/0/0: use [`SaleRecord::split_amounts`].
    #[serde(default)]
    pub cash_uzs: i64,
    #[serde(default)]
    pub card_uzs: i64,
    #[serde(default)]
    pub debt_uzs: i64,
    pub total_cost_uzs: i64,
    pub net_profit_uzs: i64,
    pub is_refund: bool,
    pub created_at: String,
    pub items: Vec<SaleItemRecord>,
    /// Kassa number the receipt was issued under (0 = unknown, an old row: show the current setting).
    #[serde(default)]
    pub kassa_no: i64,
    /// Cafe order of this sale. Only cafe sales carry it, so shop sale payloads are unchanged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cafe: Option<crate::cafe::CafeOrderRecord>,
    /// Almashtirish: the refund and the new sale of one exchange carry the same id. Absent for other receipts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exchange_id: Option<String>,
    /// Wholesale price list of the sale (snapshot of its id and name; receipt line "Narx: Ulgurji"). Empty =
    /// Chakana: omitted from the payload, so other sales are unchanged.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub price_list_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub price_list_name: String,
}

impl SaleRecord {
    /// (cash, card, debt) of this receipt; falls back to the single method for records without a split.
    pub fn split_amounts(&self) -> (i64, i64, i64) {
        if self.cash_uzs != 0 || self.card_uzs != 0 || self.debt_uzs != 0 {
            return (self.cash_uzs, self.card_uzs, self.debt_uzs);
        }
        match self.payment_method {
            PaymentMethod::Cash => (self.total_uzs, 0, 0),
            PaymentMethod::Card => (0, self.total_uzs, 0),
            PaymentMethod::Debt => (0, 0, self.total_uzs),
        }
    }

    /// True when more than one method carries money.
    pub fn is_mixed(&self) -> bool {
        let (c, k, d) = self.split_amounts();
        [c, k, d].iter().filter(|v| **v != 0).count() > 1
    }

    /// "Naqd", or "Aralash" for a split receipt.
    pub fn payment_label(&self) -> &'static str {
        if self.is_mixed() { "Aralash" } else { self.payment_method.label_uz() }
    }

    /// "Naqd", or for a split receipt "Naqd 200 000 + Karta/QR 30 000" (on-screen receipt).
    pub fn payment_summary(&self) -> String {
        if !self.is_mixed() {
            return self.payment_method.label_uz().to_string();
        }
        self.split_lines()
            .iter()
            .map(|(n, v)| format!("{n} {}", crate::db::format_uzs(v.abs())))
            .collect::<Vec<_>>()
            .join(" + ")
    }

    /// Receipt lines of a split sale: `Naqd 200 000`, `Karta/QR 30 000`, `Nasiya 10 000` (non-zero ones only).
    pub fn split_lines(&self) -> Vec<(&'static str, i64)> {
        let (c, k, d) = self.split_amounts();
        [("Naqd", c), ("Karta/QR", k), ("Nasiya", d)].into_iter().filter(|(_, v)| *v != 0).collect()
    }

    /// `K<stored kassa>-<number>`; rows from before the kassa number was stored use `fallback_kassa_no`.
    pub fn display_number(&self, fallback_kassa_no: i64) -> String {
        let k = if self.kassa_no > 0 { self.kassa_no } else { fallback_kassa_no };
        crate::db::remote::format_receipt_no(k, self.receipt_number)
    }
}

impl Database {
    pub fn get_open_shift(&self) -> DbResult<Option<Shift>> {
        self.with_conn(|conn| {
            let shift = conn
                .query_row(
                    &format!("SELECT {SHIFT_COLS} FROM shifts
                     WHERE status = 'open'
                     ORDER BY opened_at DESC
                     LIMIT 1"),
                    [],
                    shift_from_row,
                )
                .optional()?;
            Ok(shift)
        })
    }

    pub fn ensure_open_shift(&self, cashier_name: &str, opening_cash: i64) -> DbResult<Shift> {
        if let Some(shift) = self.get_open_shift()? {
            return Ok(shift);
        }

        let now = now_iso();
        let id = new_id();
        self.with_conn(|conn| {
            let next_num: i64 = conn.query_row(
                "SELECT COALESCE(MAX(shift_number), 0) + 1 FROM shifts",
                [],
                |r| r.get(0),
            )?;
            conn.execute(
                "INSERT INTO shifts (
                    id, shift_number, cashier_name, opened_at, opening_cash,
                    expected_cash, status
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?5, 'open')",
                params![id, next_num, cashier_name, now, opening_cash.max(0)],
            )?;
            Ok(Shift {
                id,
                shift_number: next_num,
                cashier_name: cashier_name.to_string(),
                opened_at: now,
                opening_cash: opening_cash.max(0),
                expected_cash: opening_cash.max(0),
                status: "open".into(),
                counted: true,
                handover_status: "none".into(),
                close_kind: "normal".into(),
                ..Default::default()
            })
        })
    }



    /// Closes the current open shift (Z-Report), enqueues `shift_close` to outbox, and opens a fresh shift.
    pub fn close_shift(&self, shift_id: &str, actual_cash: i64) -> DbResult<Shift> {
        if actual_cash < 0 {
            return Err(DbError::Validation(
                "Kassadagi haqiqiy naqd summa manfiy bo'lishi mumkin emas!".into(),
            ));
        }
        let now = now_iso();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let mut shift: Shift = tx
                .query_row(
                    &format!("SELECT {SHIFT_COLS} FROM shifts WHERE id = ?1 AND status = 'open'"),
                    params![shift_id],
                    shift_from_row,
                )
                .optional()?
                .ok_or_else(|| DbError::NotFound("Ochiq smena topilmadi".into()))?;

            let diff = actual_cash - shift.expected_cash;
            shift.closed_at = Some(now.clone());
            shift.actual_cash = Some(actual_cash);
            shift.cash_diff = Some(diff);
            shift.status = "closed".into();

            tx.execute(
                "UPDATE shifts SET closed_at = ?1, actual_cash = ?2, cash_diff = ?3, status = 'closed'
                 WHERE id = ?4",
                params![now, actual_cash, diff, shift_id],
            )?;

            enqueue_outbox(&tx, "shift_close", &shift.id, &shift)?;
            tx.commit()?;
            let _ = conn.execute_batch("PRAGMA wal_checkpoint(PASSIVE); PRAGMA optimize;");
            Ok(shift)
        })
    }

    pub fn get_shift_by_id(&self, shift_id: &str) -> DbResult<Option<Shift>> {
        self.with_conn(|conn| {
            let shift = conn
                .query_row(
                    &format!("SELECT {SHIFT_COLS} FROM shifts WHERE id = ?1"),
                    params![shift_id],
                    shift_from_row,
                )
                .optional()?;
            Ok(shift)
        })
    }



}
