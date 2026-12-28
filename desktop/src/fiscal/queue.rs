//! Durable fiscal queue: a sale is always saved first, fiscalization never blocks or loses it.
use super::providers::provider_for;
use super::{FiscalError, FiscalLine, FiscalReceipt};
use crate::db::product_tax::ProductTax;
use crate::db::sales::SaleRecord;
use crate::db::{now_iso, Database, DbResult};
use crate::profile::ShopProfile;
use rusqlite::{params, OptionalExtension};
use std::collections::HashSet;
use std::sync::Mutex;
use tracing::warn;

/// Sale ids being submitted right now. The UI thread (`register_sale`) and the 30 s retry task can reach
/// the same pending receipt at the same moment; only one of them may call the provider, otherwise a real
/// provider would register two fiscal receipts for one sale.
static IN_FLIGHT: Mutex<Option<HashSet<String>>> = Mutex::new(None);

struct Claim(String);

impl Claim {
    fn take(sale_id: &str) -> Option<Claim> {
        let mut g = IN_FLIGHT.lock().unwrap_or_else(|p| p.into_inner());
        if g.get_or_insert_with(HashSet::new).insert(sale_id.to_string()) {
            Some(Claim(sale_id.to_string()))
        } else {
            None
        }
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        let mut g = IN_FLIGHT.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(set) = g.as_mut() {
            set.remove(&self.0);
        }
    }
}

impl Database {
    fn fiscal_enqueue(&self, sale_id: &str, provider: &str) -> DbResult<()> {
        self.with_conn(|c| {
            c.execute(
                "INSERT OR IGNORE INTO fiscal_receipts (sale_id, provider, status, created_at) VALUES (?1, ?2, 'pending', ?3)",
                params![sale_id, provider, now_iso()],
            )?;
            Ok(())
        })
    }

    fn fiscal_done(&self, r: &FiscalReceipt) -> DbResult<()> {
        self.with_conn(|c| {
            c.execute(
                "UPDATE fiscal_receipts SET status='done', fiscal_sign=?2, qr_url=?3, registered_at=?4, last_error='' WHERE sale_id=?1",
                params![r.sale_id, r.fiscal_sign, r.qr_url, r.registered_at],
            )?;
            Ok(())
        })
    }

    fn fiscal_error(&self, sale_id: &str, rejected: bool, msg: &str) -> DbResult<()> {
        self.with_conn(|c| {
            c.execute(
                "UPDATE fiscal_receipts SET status = CASE WHEN ?2 THEN 'failed' ELSE status END,
                        attempts = attempts + 1, last_error = ?3 WHERE sale_id = ?1",
                params![sale_id, rejected, msg],
            )?;
            Ok(())
        })
    }

    pub fn fiscal_get(&self, sale_id: &str) -> DbResult<Option<FiscalReceipt>> {
        self.with_conn(|c| {
            Ok(c.query_row(
                "SELECT sale_id, provider, fiscal_sign, qr_url, registered_at FROM fiscal_receipts WHERE sale_id=?1 AND status='done'",
                params![sale_id],
                |r| Ok(FiscalReceipt { sale_id: r.get(0)?, provider: r.get(1)?, fiscal_sign: r.get(2)?, qr_url: r.get(3)?, registered_at: r.get(4)? }),
            )
            .optional()?)
        })
    }

    fn fiscal_status(&self, sale_id: &str) -> DbResult<Option<String>> {
        self.with_conn(|c| {
            Ok(c.query_row("SELECT status FROM fiscal_receipts WHERE sale_id=?1", params![sale_id], |r| r.get(0)).optional()?)
        })
    }

    /// Oldest pending receipts that can be sent now. With `require_mxik`, receipts that still miss a
    /// code are skipped here, so they never fill the batch and starve the ones behind them.
    fn fiscal_pending_sale_ids(&self, limit: i64, require_mxik: bool) -> DbResult<Vec<String>> {
        self.with_conn(|c| {
            let mut st = c.prepare(&format!(
                "SELECT f.sale_id FROM fiscal_receipts f
                 WHERE f.status='pending' AND NOT (?2 AND {LACKS_MXIK})
                 ORDER BY f.created_at LIMIT ?1"
            ))?;
            let rows = st.query_map(params![limit, require_mxik], |r| r.get::<_, String>(0))?;
            Ok(rows.filter_map(Result::ok).collect())
        })
    }

    /// Gives every skipped receipt a visible reason, even one that was never attempted.
    fn fiscal_note_missing_mxik(&self) -> DbResult<()> {
        self.with_conn(|c| {
            c.execute(
                &format!(
                    "UPDATE fiscal_receipts AS f SET last_error = ?1
                     WHERE f.status='pending' AND f.last_error = '' AND {LACKS_MXIK}"
                ),
                params![MISSING_MXIK],
            )?;
            Ok(())
        })
    }
}

const MISSING_MXIK: &str = "MXIK kodi kiritilmagan";

/// Setting holding the MXIK code of the cafe "Xizmat haqi" fiscal line (see [`service_charge_line`]).
/// The owner types it in "Biznes turi va modullar" ("Xizmat haqi MXIK kodi", shown while the service charge is on;
/// validated like a product MXIK). No default code is pre-filled: it must come from the tax classifier
/// (tasnif.soliq.uz). Until it is set, providers that require MXIK keep such cafe receipts queued with the visible
/// reason "MXIK kodi kiritilmagan: Xizmat haqi".
const SERVICE_MXIK_KEY: &str = "cafe_service_mxik";
const SERVICE_LINE_NAME: &str = "Xizmat haqi";

/// SQL condition: receipt `f` has at least one sold product without an MXIK code, or it is a cafe sale with a
/// service charge while the service MXIK setting (`cafe_service_mxik`, same key as [`SERVICE_MXIK_KEY`]) is empty.
const LACKS_MXIK: &str = "(EXISTS (SELECT 1 FROM sale_items si
     LEFT JOIN product_tax t ON t.product_id = si.product_id
     WHERE si.sale_id = f.sale_id AND COALESCE(t.mxik, '') = '')
  OR EXISTS (SELECT 1 FROM cafe_orders co
     WHERE co.sale_id = f.sale_id AND co.service_charge_uzs > 0
       AND COALESCE((SELECT TRIM(s.value) FROM settings s WHERE s.key = 'cafe_service_mxik'), '') = '')
  OR EXISTS (SELECT 1 FROM cafe_deliveries cd
     WHERE cd.sale_id = f.sale_id AND cd.fee_uzs > 0
       AND COALESCE((SELECT TRIM(s.value) FROM settings s WHERE s.key = 'cafe_delivery_mxik'), '') = ''))";

/// `Some(reason)` naming the products whose lines cannot be sent yet.
fn missing_mxik_message(lines: &[FiscalLine]) -> Option<String> {
    let mut names: Vec<&str> = lines.iter().filter(|l| l.mxik.is_empty()).map(|l| l.name.as_str()).collect();
    names.dedup();
    (!names.is_empty()).then(|| format!("{MISSING_MXIK}: {}", names.join(", ")))
}

/// Cafe service charge as its own fiscal line ("Xizmat haqi", qty 1, price = charge), so the sum of the lines
/// matches the receipt total. `None` for shop sales (`sale.cafe` is `None`), refunds and a zero charge.
pub(super) fn service_charge_line(sale: &SaleRecord, mxik: String) -> Option<FiscalLine> {
    let charge = sale.cafe.as_ref().map_or(0, |o| o.service_charge_uzs);
    if charge <= 0 || sale.is_refund {
        return None;
    }
    Some(FiscalLine {
        name: SERVICE_LINE_NAME.to_string(),
        barcode: String::new(),
        qty: 1,
        unit: "dona",
        unit_price: charge,
        total: charge,
        mxik,
        package_code: String::new(),
        vat_percent: crate::db::product_tax::DEFAULT_VAT_PERCENT,
    })
}

/// Cafe delivery fee as its own fiscal line ("Yetkazib berish", qty 1, price = fee), so the lines add up to the
/// receipt total. `None` without a delivery, for refunds and a zero fee. MXIK from setting `cafe_delivery_mxik`.
pub(super) fn delivery_fee_line(sale: &SaleRecord, mxik: String) -> Option<FiscalLine> {
    let fee = sale.cafe.as_ref().and_then(|o| o.delivery.as_ref()).map_or(0, |d| d.fee_uzs);
    if fee <= 0 || sale.is_refund {
        return None;
    }
    Some(FiscalLine {
        name: crate::cafe::delivery::FEE_LINE_NAME.to_string(),
        barcode: String::new(),
        qty: 1,
        unit: "dona",
        unit_price: fee,
        total: fee,
        mxik,
        package_code: String::new(),
        vat_percent: crate::db::product_tax::DEFAULT_VAT_PERCENT,
    })
}

/// Receipt lines enriched with each product's tax identifiers (defaults when none were entered), plus the cafe
/// service charge line and the delivery fee line when the sale has them.
pub(super) fn build_lines(db: &Database, sale: &SaleRecord) -> Vec<FiscalLine> {
    let mut lines = product_lines(db, sale);
    if sale.cafe.as_ref().is_some_and(|o| o.service_charge_uzs > 0) {
        let mxik = db.get_setting(SERVICE_MXIK_KEY).ok().flatten().map(|v| v.trim().to_string()).unwrap_or_default();
        lines.extend(service_charge_line(sale, mxik));
    }
    if sale.cafe.as_ref().and_then(|o| o.delivery.as_ref()).is_some_and(|d| d.fee_uzs > 0) {
        let mxik = db
            .get_setting(crate::cafe::delivery::DELIVERY_MXIK_KEY)
            .ok()
            .flatten()
            .map(|v| v.trim().to_string())
            .unwrap_or_default();
        lines.extend(delivery_fee_line(sale, mxik));
    }
    lines
}

fn product_lines(db: &Database, sale: &SaleRecord) -> Vec<FiscalLine> {
    sale.items
        .iter()
        .map(|it| {
            let tax = db.get_product_tax(&it.product_id).ok().flatten().unwrap_or_default();
            let ProductTax { mxik, package_code, vat_percent } = tax;
            FiscalLine {
                name: it.product_name.clone(),
                barcode: it.barcode.clone(),
                qty: it.base_qty,
                unit: it.unit_code(),
                unit_price: it.unit_price,
                total: it.line_total,
                mxik,
                package_code,
                vat_percent,
            }
        })
        .collect()
}

fn try_submit(db: &Database, sale: &SaleRecord, profile: &ShopProfile) -> Option<FiscalReceipt> {
    let provider = provider_for(&profile.fiscal.provider)?;
    let _claim = Claim::take(&sale.id)?;
    // Someone may have finished (or permanently rejected) it between our status check and the claim.
    match db.fiscal_status(&sale.id) {
        Ok(Some(st)) if st == "done" => return db.fiscal_get(&sale.id).ok().flatten(),
        Ok(Some(st)) if st == "failed" => return None,
        _ => {}
    }
    let lines = build_lines(db, sale);
    if provider.requires_mxik() {
        if let Some(msg) = missing_mxik_message(&lines) {
            // Never `failed`: entering the code makes the next retry succeed.
            warn!(sale = %sale.id, error = %msg, "fiskallashtirish kutmoqda");
            let _ = db.fiscal_error(&sale.id, false, &msg);
            return None;
        }
    }
    match provider.submit(sale, &lines, &profile.fiscal) {
        Ok(r) => {
            if let Err(e) = db.fiscal_done(&r) {
                warn!(error = %e, "fiskal natijani saqlab bo'lmadi");
            }
            Some(r)
        }
        Err(e) => {
            let (rejected, msg) = match e {
                FiscalError::Offline(m) => (false, m),
                FiscalError::Rejected(m) => (true, m),
            };
            warn!(sale = %sale.id, rejected, error = %msg, "fiskallashtirish bajarilmadi");
            let _ = db.fiscal_error(&sale.id, rejected, &msg);
            None
        }
    }
}

/// Queues the sale and tries to fiscalize it right away. `None` = fiscal mode is off, or the
/// receipt stays queued (offline) and will be retried by [`retry_pending`].
pub fn register_sale(db: &Database, sale: &SaleRecord) -> Option<FiscalReceipt> {
    let profile = ShopProfile::load(db);
    provider_for(&profile.fiscal.provider)?;
    if let Err(e) = db.fiscal_enqueue(&sale.id, &profile.fiscal.provider) {
        warn!(error = %e, "fiskal navbatga qo'shib bo'lmadi");
        return None;
    }
    match db.fiscal_status(&sale.id) {
        Ok(Some(st)) if st == "done" => return db.fiscal_get(&sale.id).ok().flatten(),
        // A rejected receipt is never re-sent to the authority on every reprint.
        Ok(Some(st)) if st == "failed" => return None,
        _ => {}
    }
    try_submit(db, sale, &profile)
}

/// Retries queued receipts; returns how many were fiscalized. Safe to call periodically.
pub fn retry_pending(db: &Database) -> usize {
    let profile = ShopProfile::load(db);
    let Some(provider) = provider_for(&profile.fiscal.provider) else {
        return 0;
    };
    let require_mxik = provider.requires_mxik();
    if require_mxik {
        if let Err(e) = db.fiscal_note_missing_mxik() {
            warn!(error = %e, "fiskal: MXIK holatini yozib bo'lmadi");
        }
    }
    let ids = db.fiscal_pending_sale_ids(20, require_mxik).unwrap_or_default();
    let mut done = 0;
    for id in ids {
        match db.get_sale_with_items(&id) {
            Ok(Some(sale)) => {
                if try_submit(db, &sale, &profile).is_some() {
                    done += 1;
                }
            }
            // The sale really is not there: this can never succeed.
            Ok(None) => {
                let _ = db.fiscal_error(&id, true, "sotuv topilmadi");
            }
            // Busy/locked database is transient: leave it pending for the next round.
            Err(e) => warn!(sale = %id, error = %e, "fiskal: sotuvni o'qib bo'lmadi, keyin qayta uriniladi"),
        }
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sale(id: &str) -> SaleRecord {
        SaleRecord {
            exchange_id: None,
            id: id.into(), receipt_number: 7, shift_id: String::new(), cashier_name: "k".into(),
            payment_method: crate::db::sales::PaymentMethod::Cash, customer_name: String::new(),
            subtotal_uzs: 1000, discount_uzs: 0, total_uzs: 1000, paid_uzs: 1000, change_uzs: 0,
            cash_uzs: 1000, card_uzs: 0, debt_uzs: 0,
            total_cost_uzs: 0, net_profit_uzs: 0, is_refund: false, created_at: now_iso(), items: vec![], kassa_no: 0, cafe: None,
            price_list_id: String::new(), price_list_name: String::new(),
        }
    }

    #[test]
    fn off_does_nothing_mock_registers_once() {
        let db = Database::open_in_memory().unwrap();
        let s = sale("0190aaaa-bbbb");
        assert!(register_sale(&db, &s).is_none());
        assert!(db.fiscal_get(&s.id).unwrap().is_none());

        let mut p = ShopProfile::default();
        p.fiscal.provider = "mock".into();
        p.fiscal.tin = "305".into();
        p.save(&db).unwrap();
        let r = register_sale(&db, &s).expect("mock fiskal");
        assert!(r.qr_url.contains("t=305") && !r.fiscal_sign.is_empty());
        // idempotent: same sale returns the same receipt
        assert_eq!(register_sale(&db, &s).unwrap(), r);
        assert_eq!(db.fiscal_get(&s.id).unwrap().unwrap(), r);
    }

    #[test]
    fn a_sale_in_flight_is_not_submitted_twice_and_rejected_is_not_resent() {
        let db = Database::open_in_memory().unwrap();
        let mut p = ShopProfile::default();
        p.fiscal.provider = "mock".into();
        p.save(&db).unwrap();
        let s = sale("0190dddd");
        db.fiscal_enqueue(&s.id, "mock").unwrap();

        let held = Claim::take(&s.id).expect("first claim");
        assert!(Claim::take(&s.id).is_none(), "second claim must fail");
        assert!(register_sale(&db, &s).is_none(), "in flight: no second submit");
        assert_eq!(db.fiscal_status(&s.id).unwrap().as_deref(), Some("pending"));
        drop(held);
        assert!(register_sale(&db, &s).is_some(), "claim released: submit works");

        let r = sale("0190eeee");
        db.fiscal_enqueue(&r.id, "mock").unwrap();
        db.fiscal_error(&r.id, true, "rad etildi").unwrap();
        assert!(register_sale(&db, &r).is_none());
        let attempts: i64 = db
            .with_conn(|c| Ok(c.query_row("SELECT attempts FROM fiscal_receipts WHERE sale_id=?1", params![r.id], |x| x.get(0))?))
            .unwrap();
        assert_eq!(attempts, 1, "rejected receipt must not be retried");
    }

    #[test]
    fn lines_carry_tax_identifiers_and_vat_is_inclusive() {
        let db = Database::open_in_memory().unwrap();
        let mut s = sale("0190cccc");
        let item = |pid: &str, total: i64| crate::db::sales::SaleItemRecord {
            extra: Default::default(),
            id: "i".into(), sale_id: s.id.clone(), product_id: pid.into(), product_name: "T".into(), barcode: "1".into(),
            sold_as_pack: false, pack_qty: 1, input_qty: 1, base_qty: 1, unit_price: total, unit_cost: 0,
            line_total: total, line_profit: 0, marking_code: None, is_weighed: false, unit: String::new(),
        };
        s.items = vec![item("p1", 11_200), item("p2", 5_000)];
        db.set_product_tax("p1", &ProductTax::parse("02202001001000000", "7", "12").unwrap()).unwrap();
        let lines = build_lines(&db, &s);
        assert_eq!(lines[0].mxik, "02202001001000000");
        assert_eq!(lines[0].vat_amount(), 1_200); // 11 200 includes 12% VAT
        assert_eq!(lines[1].mxik, "");              // product without tax data still works
        assert_eq!(lines[1].vat_percent, 12);
    }

    fn product(db: &Database, barcode: &str) -> String {
        db.upsert_product(crate::db::products::UpsertProductInput {
            id: None, name: format!("Tovar {barcode}"), barcode: barcode.into(), pack_barcode: None,
            category: "Ichimliklar".into(), pack_qty: 1, stock_qty: 100, min_stock_qty: 0,
            cost_price: 500, sale_price: 1000, pack_sale_price: None, is_marked: false,
        })
        .unwrap()
        .id
    }

    fn sell(db: &Database, product_id: &str) -> SaleRecord {
        let shift = db.ensure_open_shift("k", 0).unwrap();
        db.complete_sale(crate::db::sales::CheckoutInput { price_list_id: String::new(), cafe: None, split: None,
            shift_id: shift.id,
            cashier_name: "k".into(),
            payment_method: crate::db::sales::PaymentMethod::Cash,
            customer_name: String::new(),
            customer_phone: String::new(),
            discount_uzs: 0,
            paid_uzs: 1000,
            items: vec![crate::db::sales::CheckoutItemInput {
                product_id: product_id.into(), sold_as_pack: false, input_qty: 1, marking_code: None, variant_id: None,
            }],
        })
        .unwrap()
    }

    fn row(db: &Database, sale_id: &str) -> (String, String) {
        db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT status, last_error FROM fiscal_receipts WHERE sale_id=?1",
                params![sale_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap()
    }

    #[test]
    fn missing_mxik_waits_without_failing_or_blocking_others() {
        let db = Database::open_in_memory().unwrap();
        let mut p = ShopProfile::default();
        p.fiscal.provider = "test-mxik".into();
        p.save(&db).unwrap();
        let tax = ProductTax::parse("02202001001000000", "", "12").unwrap();
        let (bare, coded) = (product(&db, "111"), product(&db, "222"));

        // More blocked receipts than one retry batch, all older than the sendable one.
        let blocked: Vec<SaleRecord> = (0..25).map(|_| sell(&db, &bare)).collect();
        for s in &blocked[1..] {
            assert!(register_sale(&db, s).is_none());
        }
        db.fiscal_enqueue(&blocked[0].id, "test-mxik").unwrap(); // queued but never attempted
        db.set_product_tax(&coded, &tax).unwrap();
        let ok = sell(&db, &coded);
        db.fiscal_enqueue(&ok.id, "test-mxik").unwrap();

        assert_eq!(retry_pending(&db), 1, "the sendable receipt is not starved");
        assert_eq!(row(&db, &ok.id).0, "done");
        let (status, err) = row(&db, &blocked[1].id);
        assert_eq!(status, "pending");
        assert_eq!(err, "MXIK kodi kiritilmagan: Tovar 111");
        assert_eq!(row(&db, &blocked[0].id), ("pending".into(), "MXIK kodi kiritilmagan".into()));

        // The owner enters the code: the next rounds send everything.
        db.set_product_tax(&bare, &tax).unwrap();
        assert_eq!(retry_pending(&db) + retry_pending(&db), 25);
        assert_eq!(row(&db, &blocked[0].id), ("done".into(), String::new()));
    }

    #[test]
    fn mock_provider_does_not_require_mxik() {
        let db = Database::open_in_memory().unwrap();
        let mut p = ShopProfile::default();
        p.fiscal.provider = "mock".into();
        p.save(&db).unwrap();
        let id = product(&db, "333");
        let s = sell(&db, &id);
        assert!(register_sale(&db, &s).is_some());
    }

    #[test]
    fn weighed_lines_go_to_the_provider_in_grams_as_kg_with_vat_on_the_rounded_total() {
        let db = Database::open_in_memory().unwrap();
        let p = db
            .upsert_product_with(
                crate::db::products::UpsertProductInput {
                    id: None, name: "Olma".into(), barcode: "2000000000011".into(), pack_barcode: None,
                    category: "Mevalar".into(), pack_qty: 1, stock_qty: 20_000, min_stock_qty: 0,
                    cost_price: 5_000, sale_price: 9_999, pack_sale_price: None, is_marked: false,
                },
                crate::db::products::ProductExtras { sku: None, is_weighed: Some(true) },
            )
            .unwrap();
        let sale = sell_qty(&db, &p.id, 333);
        let lines = build_lines(&db, &sale);
        assert_eq!(lines.len(), 1);
        let l = &lines[0];
        assert_eq!((l.unit, l.qty, l.unit_price, l.total), ("kg", 333, 9_999, 3_330));
        // 12 % VAT inside 3 330: 3330 * 12 / 112 = 356,8 -> 357 (from the rounded line total).
        assert_eq!(l.vat_amount(), 357);
        // Ordinary goods keep their unit.
        let plain = product(&db, "444");
        assert_eq!(build_lines(&db, &sell(&db, &plain))[0].unit, "dona");
    }

    fn sell_qty(db: &Database, product_id: &str, qty: i64) -> SaleRecord {
        let shift = db.ensure_open_shift("k", 0).unwrap();
        db.complete_sale(crate::db::sales::CheckoutInput { price_list_id: String::new(), cafe: None, split: None,
            shift_id: shift.id,
            cashier_name: "k".into(),
            payment_method: crate::db::sales::PaymentMethod::Card,
            customer_name: String::new(),
            customer_phone: String::new(),
            discount_uzs: 0,
            paid_uzs: 0,
            items: vec![crate::db::sales::CheckoutItemInput {
                product_id: product_id.into(), sold_as_pack: false, input_qty: qty, marking_code: None, variant_id: None,
            }],
        })
        .unwrap()
    }

    fn cafe_order(sale_id: &str, service: i64) -> crate::cafe::CafeOrderRecord {
        crate::cafe::CafeOrderRecord {
            id: "o1".into(), sale_id: sale_id.into(), order_no: 3, order_day: "2026-12-26".into(),
            order_type: "dine_in".into(), table_label: String::new(), note: String::new(),
            service_charge_uzs: service, kitchen_status: "printed".into(), created_at: now_iso(), lines: vec![], loyalty: None, delivery: None,
        }
    }

    #[test]
    fn cafe_service_charge_is_a_separate_line_so_lines_add_up_to_the_total() {
        let db = Database::open_in_memory().unwrap();
        let mut s = sale("0190ffff");
        let item = |pid: &str, total: i64| crate::db::sales::SaleItemRecord {
            extra: Default::default(),
            id: "i".into(), sale_id: "0190ffff".into(), product_id: pid.into(), product_name: "Lavash".into(), barcode: String::new(),
            sold_as_pack: false, pack_qty: 1, input_qty: 1, base_qty: 1, unit_price: total, unit_cost: 0,
            line_total: total, line_profit: 0, marking_code: None, is_weighed: false, unit: String::new(),
        };
        s.items = vec![item("p1", 20_000), item("p2", 10_000)];
        s.subtotal_uzs = 30_000;
        s.total_uzs = 33_000;
        s.cafe = Some(cafe_order(&s.id, 3_000));

        let lines = build_lines(&db, &s);
        assert_eq!(lines.len(), 3);
        let service = &lines[2];
        assert_eq!((service.name.as_str(), service.qty, service.unit_price, service.total), ("Xizmat haqi", 1, 3_000, 3_000));
        assert_eq!(service.mxik, "", "no MXIK until the owner sets cafe_service_mxik");
        assert_eq!(lines.iter().map(|l| l.total).sum::<i64>(), s.total_uzs);
        assert_eq!(missing_mxik_message(&lines[2..]).as_deref(), Some("MXIK kodi kiritilmagan: Xizmat haqi"));

        db.set_setting(SERVICE_MXIK_KEY, " 10305001001000000 ").unwrap();
        assert_eq!(build_lines(&db, &s)[2].mxik, "10305001001000000");
        assert!(LACKS_MXIK.contains(SERVICE_MXIK_KEY), "SQL filter and setting key must agree");

        // Shop sales, zero charge and refunds get no extra line.
        s.cafe = None;
        assert_eq!(build_lines(&db, &s).len(), 2);
        s.cafe = Some(cafe_order(&s.id, 0));
        assert_eq!(build_lines(&db, &s).len(), 2);
        s.cafe = Some(cafe_order(&s.id, 3_000));
        s.is_refund = true;
        assert!(service_charge_line(&s, String::new()).is_none());
    }

    #[test]
    fn cafe_delivery_fee_is_a_separate_line_so_lines_add_up_to_the_total() {
        let db = Database::open_in_memory().unwrap();
        let mut s = sale("0190fffe");
        s.items = vec![crate::db::sales::SaleItemRecord {
            extra: Default::default(),
            id: "i".into(), sale_id: "0190fffe".into(), product_id: "p1".into(), product_name: "Lavash".into(), barcode: String::new(),
            sold_as_pack: false, pack_qty: 1, input_qty: 1, base_qty: 1, unit_price: 30_000, unit_cost: 0,
            line_total: 30_000, line_profit: 0, marking_code: None, is_weighed: false, unit: String::new(),
        }];
        s.subtotal_uzs = 30_000;
        s.total_uzs = 40_000;
        let mut order = cafe_order(&s.id, 0);
        order.order_type = "delivery".into();
        order.delivery = Some(crate::cafe::delivery::DeliveryInfo {
            phone: "+998 90 123 45 67".into(), address: "Chilonzor 5".into(), fee_uzs: 10_000, payment: "cod".into(),
            ..Default::default()
        });
        s.cafe = Some(order);

        let lines = build_lines(&db, &s);
        assert_eq!(lines.len(), 2);
        assert_eq!((lines[1].name.as_str(), lines[1].qty, lines[1].total), ("Yetkazib berish", 1, 10_000));
        assert_eq!(lines.iter().map(|l| l.total).sum::<i64>(), s.total_uzs);
        assert_eq!(missing_mxik_message(&lines[1..]).as_deref(), Some("MXIK kodi kiritilmagan: Yetkazib berish"));
        db.set_setting(crate::cafe::delivery::DELIVERY_MXIK_KEY, "10305001001000000").unwrap();
        assert_eq!(build_lines(&db, &s)[1].mxik, "10305001001000000");
        assert!(LACKS_MXIK.contains(crate::cafe::delivery::DELIVERY_MXIK_KEY), "SQL filter and setting key must agree");
        s.is_refund = true;
        assert!(delivery_fee_line(&s, String::new()).is_none());
    }

    #[test]
    fn vat_is_rounded_to_the_nearest_som() {
        let line = |total, vat_percent| FiscalLine {
            name: String::new(), barcode: String::new(), qty: 1, unit: "dona", unit_price: total, total,
            mxik: String::new(), package_code: String::new(), vat_percent,
        };
        assert_eq!(line(1_000, 12).vat_amount(), 107); // 107.14
        assert_eq!(line(5_000, 12).vat_amount(), 536); // 535.71
        assert_eq!(line(-5_000, 12).vat_amount(), -536);
        assert_eq!(line(11_200, 12).vat_amount(), 1_200);
        assert_eq!(line(5_000, 0).vat_amount(), 0);
        assert_eq!(line(3, 100).vat_amount(), 2); // 1.5 rounds away from zero
    }
}
