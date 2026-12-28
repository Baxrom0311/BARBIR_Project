//! Demo data for trying the app out: a realistic small beverage + grocery shop (products, suppliers, intakes with
//! expiry dates, a week of shifts and sales, nasiya customers, write-offs, quick-product sections).
//!
//! Started by a `seed_demo.flag` file in the data folder (see `main.rs`). Everything stays on this computer: the
//! queued sync events of the seeding are marked as sent, so the cloud shop and the phone are not filled with mock data.
#![allow(unused_imports)]
use super::*;
use crate::db::intake::IntakeInput;
use crate::db::products::{ProductExtras, UpsertProductInput};
use crate::db::sales::{CheckoutInput, CheckoutItemInput, PaymentMethod, PaymentSplit};
use rusqlite::params;

struct Item {
    name: &'static str,
    barcode: &'static str,
    category: &'static str,
    pack_qty: i64,
    cost: i64,
    sale: i64,
    stock_units: i64,
    min_stock: i64,
    supplier: usize,
    marked: bool,
}

const SUPPLIERS: [(&str, &str, i64, &str); 4] = [
    ("Coca-Cola Bottlers Tashkent", "+998712001010", 0, "2027-01-08"),
    ("Hydrolife Distribyutor", "+998901234567", 0, "2027-01-02"),
    ("Sut-Mahsulot MChJ", "+998935550123", 0, "2026-12-26"),
    ("Non va Qandolat", "+998977771122", 0, ""),
];

const ITEMS: [Item; 26] = [
    Item { name: "Coca-Cola 1.5L", barcode: "4780000000011", category: "Ichimliklar", pack_qty: 6, cost: 9_000, sale: 12_000, stock_units: 96, min_stock: 12, supplier: 0, marked: true },
    Item { name: "Coca-Cola 0.5L", barcode: "4780000000021", category: "Ichimliklar", pack_qty: 12, cost: 4_200, sale: 6_000, stock_units: 144, min_stock: 24, supplier: 0, marked: true },
    Item { name: "Fanta Apelsin 1L", barcode: "4780000000012", category: "Ichimliklar", pack_qty: 12, cost: 7_000, sale: 9_500, stock_units: 72, min_stock: 12, supplier: 0, marked: true },
    Item { name: "Sprite 1.5L", barcode: "4780000000031", category: "Ichimliklar", pack_qty: 6, cost: 9_000, sale: 12_000, stock_units: 48, min_stock: 12, supplier: 0, marked: true },
    Item { name: "Pepsi 2L", barcode: "4780000000014", category: "Ichimliklar", pack_qty: 6, cost: 10_000, sale: 13_000, stock_units: 4, min_stock: 12, supplier: 0, marked: true },
    Item { name: "Pepsi 0.5L", barcode: "4780000000041", category: "Ichimliklar", pack_qty: 12, cost: 4_000, sale: 5_500, stock_units: 60, min_stock: 24, supplier: 0, marked: true },
    Item { name: "Chortoq suv 0.5L", barcode: "4780000000013", category: "Suv", pack_qty: 12, cost: 2_500, sale: 4_000, stock_units: 3, min_stock: 24, supplier: 1, marked: true },
    Item { name: "Hydrolife 1.5L", barcode: "4780000000051", category: "Suv", pack_qty: 6, cost: 3_800, sale: 5_500, stock_units: 120, min_stock: 24, supplier: 1, marked: true },
    Item { name: "Hydrolife 0.5L", barcode: "4780000000052", category: "Suv", pack_qty: 12, cost: 2_200, sale: 3_000, stock_units: 240, min_stock: 36, supplier: 1, marked: true },
    Item { name: "Flash Up energetik 0.45L", barcode: "4780000000061", category: "Energetik", pack_qty: 24, cost: 7_000, sale: 9_500, stock_units: 120, min_stock: 24, supplier: 1, marked: true },
    Item { name: "Lipton Ice Tea 1L", barcode: "4780000000071", category: "Ichimliklar", pack_qty: 12, cost: 7_800, sale: 10_000, stock_units: 0, min_stock: 12, supplier: 0, marked: false },
    Item { name: "Sut 1L (Pastyorizatsiya)", barcode: "4780000000081", category: "Sut mahsulotlari", pack_qty: 12, cost: 8_500, sale: 10_500, stock_units: 36, min_stock: 12, supplier: 2, marked: false },
    Item { name: "Qatiq 0.5L", barcode: "4780000000082", category: "Sut mahsulotlari", pack_qty: 12, cost: 4_500, sale: 6_000, stock_units: 24, min_stock: 12, supplier: 2, marked: false },
    Item { name: "Qaymoq 200g", barcode: "4780000000083", category: "Sut mahsulotlari", pack_qty: 20, cost: 6_500, sale: 8_500, stock_units: 18, min_stock: 10, supplier: 2, marked: false },
    Item { name: "Tvorog 400g", barcode: "4780000000084", category: "Sut mahsulotlari", pack_qty: 10, cost: 12_000, sale: 15_000, stock_units: 14, min_stock: 6, supplier: 2, marked: false },
    Item { name: "Sariyog' 200g", barcode: "4780000000085", category: "Sut mahsulotlari", pack_qty: 20, cost: 16_000, sale: 19_500, stock_units: 30, min_stock: 10, supplier: 2, marked: false },
    Item { name: "Qora non", barcode: "4780000000101", category: "Non mahsulotlari", pack_qty: 1, cost: 2_800, sale: 3_500, stock_units: 30, min_stock: 10, supplier: 3, marked: false },
    Item { name: "Oq non", barcode: "4780000000102", category: "Non mahsulotlari", pack_qty: 1, cost: 3_200, sale: 4_000, stock_units: 40, min_stock: 10, supplier: 3, marked: false },
    Item { name: "Buxanka", barcode: "4780000000103", category: "Non mahsulotlari", pack_qty: 1, cost: 3_600, sale: 4_500, stock_units: 24, min_stock: 10, supplier: 3, marked: false },
    Item { name: "Patir", barcode: "4780000000104", category: "Non mahsulotlari", pack_qty: 1, cost: 4_000, sale: 5_000, stock_units: 20, min_stock: 8, supplier: 3, marked: false },
    Item { name: "Lavash", barcode: "4780000000105", category: "Non mahsulotlari", pack_qty: 10, cost: 2_500, sale: 3_500, stock_units: 50, min_stock: 20, supplier: 3, marked: false },
    Item { name: "Shokolad Alpen Gold", barcode: "4780000000111", category: "Qandolat", pack_qty: 24, cost: 9_500, sale: 12_000, stock_units: 48, min_stock: 12, supplier: 3, marked: false },
    Item { name: "Pechenye Oreo", barcode: "4780000000112", category: "Qandolat", pack_qty: 16, cost: 7_000, sale: 9_000, stock_units: 32, min_stock: 8, supplier: 3, marked: false },
    Item { name: "Paket (katta)", barcode: "200000000001", category: "Paketlar", pack_qty: 1, cost: 200, sale: 500, stock_units: 500, min_stock: 50, supplier: 3, marked: false },
    Item { name: "Paket (kichik)", barcode: "200000000003", category: "Paketlar", pack_qty: 1, cost: 100, sale: 300, stock_units: 600, min_stock: 50, supplier: 3, marked: false },
    Item { name: "Stakan bir martalik", barcode: "200000000002", category: "Paketlar", pack_qty: 50, cost: 150, sale: 500, stock_units: 300, min_stock: 50, supplier: 3, marked: false },
];

const QUICK: [(&str, &[&str]); 5] = [
    ("Sut mahsulotlari", &["4780000000081", "4780000000082", "4780000000083", "4780000000084", "4780000000085"]),
    ("Non mahsulotlari", &["4780000000101", "4780000000102", "4780000000103", "4780000000104", "4780000000105"]),
    ("Ichimliklar", &["4780000000011", "4780000000021", "4780000000012", "4780000000014", "4780000000013", "4780000000052"]),
    ("Qandolat", &["4780000000111", "4780000000112"]),
    ("Paketlar", &["200000000001", "200000000003", "200000000002"]),
];

/// Small deterministic generator: the same demo shop every time.
struct Lcg(u64);
impl Lcg {
    fn next(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) % n.max(1)
    }
}

/// A random 4-digit PIN for a demo person (never a fixed, publicly known default).
fn random_demo_pin() -> String {
    format!("{:04}", Uuid::new_v4().as_u128() % 10_000)
}

impl Database {
    /// Fills an EMPTY shop (no products, sales, suppliers or customers) with demo data. A shop that already has
    /// business data is refused: nothing is wiped and no real queued event is touched. The demo cashiers get random
    /// PINs (never a known default); they are returned on the lines after the first one of the summary, to be shown
    /// to the owner once.
    pub fn seed_demo_shop(&self, _backup_dir: Option<&Path>) -> DbResult<String> {
        let existing: i64 = self.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT (SELECT COUNT(*) FROM products) + (SELECT COUNT(*) FROM sales)
                      + (SELECT COUNT(*) FROM suppliers) + (SELECT COUNT(*) FROM customers)",
                [],
                |r| r.get(0),
            )?)
        })?;
        if existing > 0 {
            return Err(DbError::Validation("Demo ma'lumotlar faqat bo'sh bazaga yuklanadi".into()));
        }
        // Events queued before this point are real (for example the owner account) and stay pending.
        let outbox_baseline: i64 = self.with_conn(|conn| {
            Ok(conn.query_row("SELECT COALESCE(MAX(rowid), 0) FROM sync_outbox", [], |r| r.get(0))?)
        })?;

        // ---- people (a demo person that already exists gets a fresh random PIN too)
        let mut pins: Vec<(String, String)> = Vec::new();
        let mut staff = |name: &str, role: &str| -> Option<crate::db::staff::Staff> {
            let found = self
                .list_staff(true)
                .ok()
                .and_then(|list| list.into_iter().find(|s| s.full_name == name));
            if let Some(s) = found {
                for _ in 0..40 {
                    let pin = random_demo_pin();
                    if self.set_staff_pin(&s.id, &pin).is_ok() {
                        pins.push((name.to_string(), pin));
                        break;
                    }
                }
                return Some(s);
            }
            for _ in 0..40 {
                let pin = random_demo_pin();
                if let Ok(s) = self.create_staff(name, role, &pin) {
                    pins.push((name.to_string(), pin));
                    return Some(s);
                }
            }
            None
        };
        let dilnoza = staff("Dilnoza", "kassir");
        let jasur = staff("Jasur", "kassir");
        let _aziza = staff("Aziza", "omborchi");

        // ---- suppliers
        let mut supplier_ids = Vec::new();
        for (name, phone, debt, deadline) in SUPPLIERS {
            let s = self.create_supplier_with_deadline(name, phone, "", debt, deadline)?;
            supplier_ids.push(s.id);
        }

        // ---- products (stock arrives by intake below, so suppliers and debts are consistent)
        let mut ids: Vec<String> = Vec::new();
        for it in &ITEMS {
            let p = self.upsert_product(UpsertProductInput {
                id: None,
                name: it.name.into(),
                barcode: it.barcode.into(),
                pack_barcode: None,
                category: it.category.into(),
                pack_qty: it.pack_qty,
                stock_qty: 0,
                min_stock_qty: it.min_stock,
                cost_price: it.cost,
                sale_price: it.sale,
                pack_sale_price: None,
                is_marked: it.marked,
            })?;
            ids.push(p.id);
        }
        // two goods sold by weight (kg)
        for (name, barcode, cost, sale, grams) in [("Olma (kg)", "4780000000201", 9_000, 14_000, 40_000), ("Pomidor (kg)", "4780000000202", 12_000, 18_000, 25_000)] {
            let _ = self.upsert_product_with(
                UpsertProductInput {
                    id: None,
                    name: name.into(),
                    barcode: barcode.into(),
                    pack_barcode: None,
                    category: "Sabzavot va mevalar".into(),
                    pack_qty: 1,
                    stock_qty: grams,
                    min_stock_qty: 5_000,
                    cost_price: cost,
                    sale_price: sale,
                    pack_sale_price: None,
                    is_marked: false,
                },
                ProductExtras { sku: None, is_weighed: Some(true) },
            );
        }

        // ---- intakes: one partiya per supplier; some lines carry an expiry date
        let today = chrono::Utc::now().with_timezone(&tashkent_offset()).date_naive();
        for (si, sname) in SUPPLIERS.iter().map(|s| s.0).enumerate() {
            let mut lines: Vec<(IntakeInput, Option<String>)> = Vec::new();
            let mut total = 0i64;
            for (i, it) in ITEMS.iter().enumerate().filter(|(_, it)| it.supplier == si && it.stock_units > 0) {
                total += it.stock_units * it.cost;
                let expiry = match (si, i % 3) {
                    (2, 0) => Some((today + chrono::Duration::days(5)).format("%Y-%m-%d").to_string()),
                    (2, _) => Some((today + chrono::Duration::days(12)).format("%Y-%m-%d").to_string()),
                    (3, 0) if it.category == "Non mahsulotlari" => Some((today + chrono::Duration::days(2)).format("%Y-%m-%d").to_string()),
                    _ => None,
                };
                lines.push((
                    IntakeInput {
                        supplier_id: Some(supplier_ids[si].clone()),
                        supplier_name: sname.into(),
                        product_id: ids[i].clone(),
                        packs_qty: 0,
                        units_qty: it.stock_units,
                        entered_as_pack_cost: false,
                        entered_price: it.cost,
                        paid_uzs: 0,
                        notes: "Demo kirim".into(),
                        created_by: "baxrom".into(),
                    },
                    expiry,
                ));
            }
            if lines.is_empty() {
                continue;
            }
            // about two thirds paid: the rest stays as the supplier debt
            let _ = self.record_intake_batch(lines, total * 2 / 3);
        }

        // ---- customers with nasiya
        let mut customers: Vec<String> = Vec::new();
        for (name, phone, debt) in [("Karimov Jasur", "+998901112233", 185_000), ("Aliyeva Dilnoza", "+998935556677", 64_500), ("Toshpo'latov Aziz", "+998977778899", 0), ("Rahimova Malika", "+998909990011", 312_000)] {
            if let Ok(c) = self.create_customer(name, phone, debt, "Demo mijoz", "baxrom") {
                customers.push(c.full_name);
            }
        }

        // ---- a week of shifts and sales (backdated), then today's open shift and a forgotten one
        let mut rng = Lcg(2026);
        let (Some(dil), Some(jas)) = (dilnoza, jasur) else {
            return Ok("Demo: xodimlar yaratilmadi".into());
        };
        let tz = tashkent_offset();
        let mut sales_total = 0usize;
        let sellable: Vec<usize> = (0..ITEMS.len()).filter(|i| ITEMS[*i].stock_units >= 24).collect();
        let mut make_sales = |shift_id: &str, cashier: &str, count: u64, rng: &mut Lcg| -> Vec<String> {
            let mut made = Vec::new();
            for _ in 0..count {
                let lines = 1 + rng.next(4) as usize;
                let mut items = Vec::new();
                let mut total = 0i64;
                for _ in 0..lines {
                    let idx = sellable[rng.next(sellable.len() as u64) as usize];
                    let qty = 1 + rng.next(3) as i64;
                    total += ITEMS[idx].sale * qty;
                    items.push(CheckoutItemInput { product_id: ids[idx].clone(), sold_as_pack: false, input_qty: qty, marking_code: None, variant_id: None });
                }
                let roll = rng.next(100);
                let (split, customer) = if roll < 68 {
                    (PaymentSplit { cash_tendered: (total + 999) / 1000 * 1000, card: 0, debt: 0 }, String::new())
                } else if roll < 94 {
                    (PaymentSplit { cash_tendered: 0, card: total, debt: 0 }, String::new())
                } else {
                    let who = customers.get(rng.next(customers.len() as u64) as usize).cloned().unwrap_or_default();
                    (PaymentSplit { cash_tendered: 0, card: 0, debt: total }, who)
                };
                let sale = self.complete_sale_unchecked(CheckoutInput { price_list_id: String::new(), cafe: None,
                    split: Some(split),
                    shift_id: shift_id.into(),
                    cashier_name: cashier.into(),
                    payment_method: PaymentMethod::Cash,
                    customer_name: customer,
                    customer_phone: String::new(),
                    discount_uzs: 0,
                    paid_uzs: 0,
                    items,
                });
                if let Ok(s) = sale {
                    made.push(s.id);
                }
            }
            made
        };
        let backdate = |shift_id: &str, sale_ids: &[String], day: chrono::NaiveDate, open_h: u32, close_h: u32| -> DbResult<()> {
            let at = |h: u32, m: u32| -> String {
                day.and_hms_opt(h, m, 0)
                    .and_then(|n| tz.from_local_datetime(&n).single())
                    .map(|d| d.with_timezone(&chrono::Utc).to_rfc3339())
                    .unwrap_or_else(now_iso)
            };
            self.with_conn(|conn| {
                conn.execute(
                    "UPDATE shifts SET opened_at = ?1, closed_at = CASE WHEN status = 'closed' THEN ?2 ELSE closed_at END WHERE id = ?3",
                    params![at(open_h, 5), at(close_h, 10), shift_id],
                )?;
                let span = (close_h - open_h).max(1) as usize;
                for (n, sid) in sale_ids.iter().enumerate() {
                    let h = open_h + ((n * span) / sale_ids.len().max(1)) as u32;
                    conn.execute("UPDATE sales SET created_at = ?1 WHERE id = ?2", params![at(h.min(23), (n as u32 * 7) % 60), sid])?;
                }
                Ok(())
            })
        };
        for back in (1..=6).rev() {
            let day = today - chrono::Duration::days(back);
            let (who, name) = if back % 2 == 0 { (&dil, "Dilnoza") } else { (&jas, "Jasur") };
            if back == 1 {
                continue; // yesterday belongs to the forgotten shift below
            }
            let Ok(shift) = self.open_shift_for(&who.id, 300_000) else { continue };
            let sales = make_sales(&shift.id, name, 9 + rng.next(8), &mut rng);
            sales_total += sales.len();
            let expected = self.open_shift_of(&who.id).ok().flatten().map(|s| s.expected_cash).unwrap_or(0);
            let diff = [0i64, 0, -5_000, 0, 2_000][rng.next(5) as usize];
            let _ = self.close_shift_as(&shift.id, Some(expected + diff), &who.id);
            let _ = backdate(&shift.id, &sales, day, 9, 19);
        }
        // yesterday: Jasur never closed his shift (the amber "previous shift not closed" card)
        if let Ok(shift) = self.open_shift_for(&jas.id, 250_000) {
            let sales = make_sales(&shift.id, "Jasur", 7, &mut rng);
            sales_total += sales.len();
            let _ = backdate(&shift.id, &sales, today - chrono::Duration::days(1), 9, 20);
        }
        // today: Dilnoza's open shift
        if let Ok(shift) = self.open_shift_for(&dil.id, 300_000) {
            let sales = make_sales(&shift.id, "Dilnoza", 12, &mut rng);
            sales_total += sales.len();
        }

        // ---- write-offs
        for (i, reason, qty) in [(0usize, "Singan", 2i64), (11, "Muddati o'tgan", 3), (16, "Namuna", 1)] {
            let _ = self.record_writeoff(&ids[i], qty, reason, "baxrom");
        }

        // ---- quick sections of the sales screen
        for (group, barcodes) in QUICK {
            if let Ok(gid) = self.create_quick_group(group) {
                for bc in barcodes {
                    if let Some(i) = ITEMS.iter().position(|it| it.barcode == *bc) {
                        let _ = self.add_quick_item(&gid, &ids[i]);
                    }
                }
            }
        }

        // The mock data stays on this computer: only the events queued by this seeding are marked as sent.
        let now = now_iso();
        let _ = self.with_conn(|conn| {
            conn.execute(
                "UPDATE sync_outbox SET status = 'synced', synced_at = ?2 WHERE status = 'pending' AND rowid > ?1",
                params![outbox_baseline, now],
            )?;
            Ok(())
        });
        let mut summary =
            format!("Demo: {} tovar, {} ta'minotchi, {} sotuv", ITEMS.len() + 2, SUPPLIERS.len(), sales_total);
        for (name, pin) in &pins {
            summary.push_str(&format!("\n{name}: PIN {pin}"));
        }
        Ok(summary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_demo_shop_has_products_a_week_of_sales_and_a_forgotten_shift() {
        let db = Database::open_in_memory().unwrap();
        let pending_before = db.pending_outbox_count().unwrap();
        let summary = db.seed_demo_shop(None).unwrap();
        assert!(summary.starts_with("Demo:"), "{summary}");
        let products = db.search_products("", crate::db::products::ProductFilter::All, None, 500).unwrap();
        assert!(products.len() >= 28, "{}", products.len());
        assert!(products.iter().any(|p| p.stock_qty <= 0), "an empty product for the Tugagan chip");
        assert!(db.list_quick_groups().unwrap().len() >= 4);
        assert!(db.expiring_count(crate::db::intake::EXPIRY_SOON_DAYS).unwrap_or(0) > 0);
        // a closed week, today's open shift and Jasur's forgotten one
        let open = db.list_open_shifts().unwrap();
        assert_eq!(open.len(), 2, "{open:?}");
        let stale = db.stale_open_shifts(14).unwrap();
        assert_eq!(stale.len(), 1);
        assert_eq!(stale[0].cashier_name, "Jasur");
        let report = db.get_period_analytics(1).unwrap();
        assert!(report.sales_count > 20, "{}", report.sales_count);
        // nothing of the seeding is queued for the cloud; what was pending before it still is
        assert_eq!(db.pending_outbox_count().unwrap(), pending_before);
    }

    #[test]
    fn demo_cashiers_get_random_pins_not_the_old_defaults() {
        let _guard = crate::db::security::PIN_TEST_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let db = Database::open_in_memory().unwrap();
        let summary = db.seed_demo_shop(None).unwrap();
        let pins: Vec<(String, String)> = summary
            .lines()
            .skip(1)
            .filter_map(|l| l.split_once(": PIN "))
            .map(|(n, p)| (n.to_string(), p.to_string()))
            .collect();
        assert_eq!(pins.len(), 3, "{summary}");
        for (name, pin) in &pins {
            assert_eq!(pin.len(), 4, "{name}");
            assert!(pin.chars().all(|c| c.is_ascii_digit()));
            let staff = db.authenticate_pin(pin).ok().flatten();
            assert_eq!(staff.map(|s| s.full_name).as_deref(), Some(name.as_str()), "the printed PIN logs that person in");
        }
    }

    #[test]
    fn the_demo_refuses_a_shop_that_already_has_data_and_leaves_pending_events_alone() {
        let db = Database::open_in_memory().unwrap();
        db.create_supplier_with_deadline("Real Ta'minotchi", "+998 90 123 45 67", "", 0, "").unwrap();
        let pending_before = db.pending_outbox_count().unwrap();
        assert!(db.seed_demo_shop(None).is_err());
        assert_eq!(db.pending_outbox_count().unwrap(), pending_before);
        assert_eq!(db.list_suppliers().unwrap().len(), 1, "nothing was wiped");
    }
}
