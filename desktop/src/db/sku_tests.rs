//! Product SKU, weighed flag, SKU-aware search and the migration that adds them.
use super::products::{Product, ProductExtras, ProductFilter, UpsertProductInput};
use super::*;

fn input(name: &str, barcode: &str) -> UpsertProductInput {
    UpsertProductInput {
        id: None,
        name: name.into(),
        barcode: barcode.into(),
        pack_barcode: None,
        category: "Ichimliklar".into(),
        pack_qty: 1,
        stock_qty: 50,
        min_stock_qty: 1,
        cost_price: 1_000,
        sale_price: 2_000,
        pack_sale_price: None,
        is_marked: false,
    }
}

fn extras(sku: Option<&str>, weighed: Option<bool>) -> ProductExtras {
    ProductExtras { sku: sku.map(str::to_string), is_weighed: weighed }
}

fn weighed(db: &Database, name: &str, barcode: &str) -> Product {
    db.upsert_product_with(input(name, barcode), extras(None, Some(true))).expect("weighed product")
}

fn search(db: &Database, q: &str) -> Vec<String> {
    db.search_products(q, ProductFilter::All, None, 50)
        .expect("search")
        .into_iter()
        .map(|p| p.name)
        .collect()
}

#[test]
fn weighed_skus_start_at_one_and_increase() {
    let db = Database::open_in_memory().expect("db");
    let a = weighed(&db, "Olma", "2000000000011");
    let b = weighed(&db, "Banan", "2000000000028");
    let c = weighed(&db, "Non", "2000000000035");
    assert_eq!((a.sku.as_str(), b.sku.as_str(), c.sku.as_str()), ("1", "2", "3"));
    assert!(a.is_weighed);
    // A deleted number is not handed out again while a higher one is still alive.
    db.delete_product(&a.id).expect("delete");
    let d = weighed(&db, "Nok", "2000000000042");
    assert_eq!(d.sku, "4");
    // The freed code can be typed by hand for another product.
    let e = db
        .upsert_product_with(input("Qo'lda", "2000000000059"), extras(Some("1"), None))
        .expect("manual reuse of a freed sku");
    assert_eq!(e.sku, "1");
}

#[test]
fn non_weighed_without_sku_gets_the_next_number_and_manual_sku_is_allowed() {
    let db = Database::open_in_memory().expect("db");
    let plain = db.upsert_product(input("Suv", "4780000000011")).expect("plain");
    assert_eq!(plain.sku, "1", "every new product is numbered automatically");
    assert!(!plain.is_weighed);
    let manual = db
        .upsert_product_with(input("Choy", "4780000000028"), extras(Some("  ch7 "), None))
        .expect("manual");
    assert_eq!(manual.sku, "ch7");
    // Manual numeric SKUs are taken into account by the auto-numbering.
    let w = weighed(&db, "Uzum", "2000000000066");
    assert_eq!(w.sku, "2");
    db.upsert_product_with(input("Anor", "2000000000073"), extras(Some("3"), Some(true))).expect("manual 3");
    assert_eq!(weighed(&db, "Behi", "2000000000080").sku, "4");
}

#[test]
fn auto_numbering_skips_a_number_a_non_weighed_product_already_uses() {
    let db = Database::open_in_memory().expect("db");
    db.upsert_product_with(input("Qo'lda 1", "4780000000035"), extras(Some("1"), None)).expect("p");
    assert_eq!(weighed(&db, "Olma", "2000000000011").sku, "2");
}

#[test]
fn duplicate_sku_is_rejected_case_insensitively_with_uzbek_message() {
    let db = Database::open_in_memory().expect("db");
    let first = db.upsert_product_with(input("Suv", "4780000000011"), extras(Some("Ab1"), None)).expect("first");
    let err = db
        .upsert_product_with(input("Sok", "4780000000028"), extras(Some("aB1"), None))
        .expect_err("duplicate");
    assert!(err.to_string().contains("Bu SKU kod boshqa tovarda band: Suv"), "{err}");
    // Saving the same product again with its own SKU is fine.
    let mut same = input("Suv", "4780000000011");
    same.id = Some(first.id.clone());
    assert!(db.upsert_product_with(same, extras(Some("AB1"), None)).is_ok());
    // Invalid characters / over-long codes are rejected too.
    assert!(db.upsert_product_with(input("X", "4780000000042"), extras(Some("a b"), None)).is_err());
    assert!(db.upsert_product_with(input("X", "4780000000042"), extras(Some("12345678901"), None)).is_err());
}

#[test]
fn editing_never_loses_the_sku_or_weighed_flag() {
    let db = Database::open_in_memory().expect("db");
    let w = weighed(&db, "Olma", "2000000000011");
    assert_eq!(w.sku, "1");
    // Legacy caller (no extras) re-saves the product: nothing is lost.
    let mut edit = input("Olma qizil", "2000000000011");
    edit.id = Some(w.id.clone());
    let after = db.upsert_product(edit).expect("legacy edit");
    assert_eq!((after.sku.as_str(), after.is_weighed), ("1", true));
    // UI edit with the SKU field cleared on a weighed product keeps the code.
    let mut edit = input("Olma qizil", "2000000000011");
    edit.id = Some(w.id.clone());
    let after = db.upsert_product_with(edit, extras(Some(""), Some(true))).expect("cleared field");
    assert_eq!(after.sku, "1");
    assert_eq!(db.get_product_by_id(&w.id).expect("get").sku, "1");
}

#[test]
fn concurrent_saves_get_distinct_consecutive_skus() {
    let db = Database::open_in_memory().expect("db");
    let mut handles = Vec::new();
    for i in 0..12 {
        let db = db.clone();
        handles.push(std::thread::spawn(move || {
            db.upsert_product_with(
                input(&format!("Tarozi {i}"), &format!("20000000{i:05}")),
                extras(None, Some(true)),
            )
            .map(|p| p.sku)
        }));
    }
    let mut skus: Vec<u32> = handles
        .into_iter()
        .map(|h| h.join().expect("thread").expect("save").parse().expect("numeric"))
        .collect();
    skus.sort_unstable();
    assert_eq!(skus, (1..=12).collect::<Vec<u32>>());
}

#[test]
fn product_json_without_sku_fields_still_parses_and_outbox_carries_them() {
    let old = serde_json::json!({
        "id": "p1", "name": "Chai", "barcode": "4780000000004", "pack_barcode": null,
        "category": "Oziq", "pack_qty": 1, "min_stock_qty": 1, "cost_price": 1, "sale_price": 2,
        "pack_sale_price": null, "is_marked": false, "is_active": true,
        "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-01T00:00:00Z"
    });
    let p: Product = serde_json::from_value(old).expect("old payload parses");
    assert_eq!(p.sku, "");
    assert!(!p.is_weighed);

    let db = Database::open_in_memory().expect("db");
    let w = weighed(&db, "Olma", "2000000000011");
    let payload: String = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT payload FROM sync_outbox WHERE entity_id = ?1 AND event_type = 'product_upsert' ORDER BY rowid DESC LIMIT 1",
                params![w.id],
                |r| r.get(0),
            )?)
        })
        .expect("outbox");
    let v: serde_json::Value = serde_json::from_str(&payload).expect("json");
    assert_eq!(v["sku"], "1");
    assert_eq!(v["is_weighed"], true);
}

#[test]
fn remote_edit_without_sku_keeps_local_sku_and_clashing_remote_sku_is_ignored() {
    let db = Database::open_in_memory().expect("db");
    let w = weighed(&db, "Olma", "2000000000011");
    let other = db
        .upsert_product_with(input("Suv", "4780000000011"), extras(Some("77"), None))
        .expect("other");
    let remote = |p: &Product, sku: &str, weighed: bool, name: &str| {
        let mut r = p.clone();
        r.name = name.into();
        r.sku = sku.into();
        r.is_weighed = weighed;
        r.updated_at = "2999-01-01T00:00:00Z".into();
        r
    };
    // Phone edit: no sku, not weighed -> local values survive.
    db.merge_remote_products_with(&[remote(&w, "", false, "Olma yangi")], false).expect("merge");
    let after = db.get_product_by_id(&w.id).expect("get");
    assert_eq!((after.name.as_str(), after.sku.as_str(), after.is_weighed), ("Olma yangi", "1", true));
    // Remote tries to take another product's SKU -> ignored.
    let mut r = remote(&w, "77", true, "Olma 3");
    r.updated_at = "2999-02-01T00:00:00Z".into();
    db.merge_remote_products_with(&[r], false).expect("merge");
    assert_eq!(db.get_product_by_id(&w.id).expect("get").sku, "1");
    assert_eq!(db.get_product_by_id(&other.id).expect("get").sku, "77");
}

#[test]
fn search_by_name_sku_prefix_and_barcode_with_ranking() {
    let db = Database::open_in_memory().expect("db");
    let olma = weighed(&db, "Olma", "2000000000011"); // sku 1
    let _ = weighed(&db, "Banan", "2000000000028"); // sku 2
    for i in 3..=12 {
        weighed(&db, &format!("Meva {i}"), &format!("20000001{i:05}"));
    }
    // Name search.
    assert_eq!(search(&db, "olm"), vec!["Olma"]);
    // Exact SKU first, then the prefix matches (10, 11, 12).
    let r = search(&db, "1");
    assert_eq!(r[0], "Olma");
    assert!(r.contains(&"Meva 10".to_string()) && r.contains(&"Meva 12".to_string()), "{r:?}");
    // Exact SKU wins even with a limit of one result.
    let top = db.search_products("1", ProductFilter::All, None, 1).expect("search");
    assert_eq!(top.len(), 1);
    assert_eq!(top[0].id, olma.id);
    // Barcode search unchanged.
    assert_eq!(search(&db, "2000000000028"), vec!["Banan"]);
    // Case-insensitive alphanumeric SKU.
    db.upsert_product_with(input("Suv", "4780000000011"), extras(Some("Sx9"), None)).expect("suv");
    assert_eq!(search(&db, "sx9"), vec!["Suv"]);
}

#[test]
fn barcode_has_priority_over_sku_and_long_codes_are_never_skus() {
    let db = Database::open_in_memory().expect("db");
    // Product A has barcode "555"; product B has SKU "555".
    let a = db.upsert_product(input("Barcode A", "555")).expect("a");
    db.upsert_product_with(input("Sku B", "4780000000011"), extras(Some("555"), None)).expect("b");
    let m = db.resolve_scanned_code("555").expect("resolve").expect("found");
    assert_eq!(m.product.id, a.id, "a barcode always beats a SKU");
    assert_eq!(search(&db, "555")[0], "Barcode A");

    // SKU only resolves when no barcode matches.
    let w = weighed(&db, "Olma", "2000000000011");
    let m = db.resolve_scanned_code(&w.sku).expect("resolve").expect("sku hit");
    assert_eq!(m.product.id, w.id);
    assert!(!m.matched_pack_barcode);

    // A full barcode that is unknown never turns into a SKU lookup.
    assert!(db.resolve_scanned_code("4780099999999").expect("resolve").is_none());
    assert!(!super::products::looks_like_sku("4780012345678"));
    // The real 13-digit barcode of a product still resolves as a barcode.
    let m = db.resolve_scanned_code("2000000000011").expect("resolve").expect("barcode");
    assert_eq!(m.product.id, w.id);
    // Inactive products are not found by SKU.
    db.delete_product(&w.id).expect("delete");
    assert!(db.resolve_scanned_code(&w.sku).expect("resolve").is_none());
}

#[test]
fn fts_stays_correct_after_update_and_delete() {
    let db = Database::open_in_memory().expect("db");
    let w = weighed(&db, "Olma", "2000000000011");
    assert_eq!(search(&db, "1"), vec!["Olma"]);
    // Rename + new SKU: old name and old SKU stop matching, new ones match.
    let mut edit = input("Nok", "2000000000011");
    edit.id = Some(w.id.clone());
    db.upsert_product_with(edit, extras(Some("K9"), Some(true))).expect("edit");
    assert!(search(&db, "olma").is_empty());
    assert_eq!(search(&db, "k9"), vec!["Nok"]);
    assert_eq!(search(&db, "nok"), vec!["Nok"]);
    // Delete: gone from search and the index stays consistent.
    db.delete_product(&w.id).expect("delete");
    assert!(search(&db, "k9").is_empty());
    assert!(search(&db, "nok").is_empty());
    assert!(!db.ensure_fts5_healthy().expect("health"), "index must not have drifted");
}

#[test]
fn old_database_is_migrated_and_indexed_for_sku_search() {
    let path = std::env::temp_dir().join(format!("baribr-sku-migration-{}.db", new_id()));
    {
        let conn = Connection::open(&path).expect("old db");
        conn.execute_batch(
            "CREATE TABLE products (
                id TEXT PRIMARY KEY, name TEXT NOT NULL, barcode TEXT NOT NULL UNIQUE,
                pack_barcode TEXT UNIQUE, category TEXT NOT NULL DEFAULT 'Ichimliklar',
                pack_qty INTEGER NOT NULL DEFAULT 1, stock_qty INTEGER NOT NULL DEFAULT 0,
                min_stock_qty INTEGER NOT NULL DEFAULT 10, cost_price INTEGER NOT NULL DEFAULT 0,
                sale_price INTEGER NOT NULL DEFAULT 0, pack_sale_price INTEGER,
                is_marked INTEGER NOT NULL DEFAULT 0, is_active INTEGER NOT NULL DEFAULT 1,
                created_at TEXT NOT NULL, updated_at TEXT NOT NULL);
             CREATE VIRTUAL TABLE products_fts USING fts5(name, barcode, pack_barcode, category,
                content='products', content_rowid='rowid');
             CREATE TRIGGER products_ai AFTER INSERT ON products BEGIN
                INSERT INTO products_fts(rowid, name, barcode, pack_barcode, category)
                VALUES (new.rowid, new.name, new.barcode, COALESCE(new.pack_barcode, ''), new.category);
             END;
             INSERT INTO products (id, name, barcode, created_at, updated_at)
                VALUES ('old1', 'Eski Cola', '4780000000999', 'x', 'x');",
        )
        .expect("old schema");
    }
    let db = Database::open(&path).expect("migrating open");
    let old = db.get_product_by_id("old1").expect("old row");
    assert_eq!((old.sku.as_str(), old.is_weighed), ("", false));
    assert_eq!(search(&db, "cola"), vec!["Eski Cola"], "existing rows are re-indexed");
    let w = weighed(&db, "Olma", "2000000000011");
    assert_eq!(w.sku, "1");
    assert_eq!(search(&db, "1"), vec!["Olma"]);
    drop(db);
    // Opening a second time is a no-op.
    let db = Database::open(&path).expect("reopen");
    assert_eq!(db.get_product_by_id(&w.id).expect("get").sku, "1");
    drop(db);
    let _ = std::fs::remove_file(&path);
}

#[test]
fn every_new_product_gets_its_sequence_number_as_sku() {
    let db = Database::open_in_memory().expect("db");
    // The SKU is never optional: the 1st product is 1 ... the 878th is 878 (dona and weighed share one counter).
    for i in 1..=878u32 {
        let name = format!("Tovar {i}");
        let barcode = format!("47800{i:08}");
        let p = if i % 7 == 0 {
            db.upsert_product_with(input(&name, &barcode), extras(None, Some(true)))
        } else {
            db.upsert_product(input(&name, &barcode))
        }
        .expect("save");
        assert_eq!(p.sku, i.to_string(), "product number {i}");
    }
    assert_eq!(db.next_free_sku().expect("next"), "879");
    // Editing keeps the code, also when the caller sends an empty SKU.
    let first = db.search_products("Tovar 1", ProductFilter::All, None, 1).expect("search").remove(0);
    let mut edit = input("Tovar 1 yangi", &first.barcode);
    edit.id = Some(first.id.clone());
    let after = db.upsert_product_with(edit, extras(Some(""), None)).expect("edit");
    assert_eq!(after.sku, first.sku);
    // A product that never had a code (old data) gets one the next time it is saved.
    db.with_conn(|c| {
        c.execute("UPDATE products SET sku = '' WHERE id = ?1", params![first.id])?;
        Ok(())
    })
    .expect("legacy");
    let mut edit = input("Tovar 1 yangi", &first.barcode);
    edit.id = Some(first.id.clone());
    assert_eq!(db.upsert_product(edit).expect("legacy edit").sku, "879");
}
