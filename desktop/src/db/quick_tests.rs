use super::products::UpsertProductInput;
use super::*;

fn product(db: &Database, name: &str, barcode: &str) -> String {
    db.upsert_product(UpsertProductInput {
        id: None,
        name: name.into(),
        barcode: barcode.into(),
        pack_barcode: None,
        category: "T".into(),
        pack_qty: 1,
        stock_qty: 10,
        min_stock_qty: 1,
        cost_price: 1_000,
        sale_price: 2_000,
        pack_sale_price: None,
        is_marked: false,
    })
    .unwrap()
    .id
}

#[test]
fn sections_hold_products_in_the_owners_order() {
    let db = Database::open_in_memory().unwrap();
    let (a, b) = (product(&db, "Qora non", "4780000000101"), product(&db, "Oq non", "4780000000102"));
    let non = db.create_quick_group("Non mahsulotlari").unwrap();
    let sut = db.create_quick_group("Sut mahsulotlari").unwrap();
    assert!(db.create_quick_group("non mahsulotlari").is_err(), "no duplicate names");
    assert!(db.create_quick_group("A").is_err());
    db.add_quick_item(&non, &a).unwrap();
    db.add_quick_item(&non, &b).unwrap();
    db.add_quick_item(&non, &a).unwrap(); // twice is harmless
    assert_eq!(db.list_quick_items(&non).unwrap().iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["Qora non", "Oq non"]);
    assert!(db.add_quick_item(&non, "missing").is_err());
    assert_eq!(db.list_quick_groups().unwrap().iter().map(|g| (g.name.as_str(), g.count)).collect::<Vec<_>>(), [("Non mahsulotlari", 2), ("Sut mahsulotlari", 0)]);

    db.move_quick_group(&sut, -1).unwrap();
    assert_eq!(db.list_quick_groups().unwrap()[0].name, "Sut mahsulotlari");
    db.move_quick_group(&sut, -1).unwrap(); // already first: nothing happens
    db.rename_quick_group(&non, "Non").unwrap();
    db.remove_quick_item(&non, &a).unwrap();
    assert_eq!(db.list_quick_items(&non).unwrap().len(), 1);
    // a deactivated product disappears from the cashier's list
    db.with_conn(|c| Ok(c.execute("UPDATE products SET is_active = 0 WHERE id = ?1", params![b])?)).unwrap();
    assert!(db.list_quick_items(&non).unwrap().is_empty());
    db.delete_quick_group(&non).unwrap();
    assert_eq!(db.list_quick_groups().unwrap().len(), 1);
}

#[test]
fn moving_a_product_persists_and_the_cashier_list_follows() {
    let db = Database::open_in_memory().unwrap();
    let ids: Vec<String> = ["A non", "B non", "C non", "D non"].iter().enumerate().map(|(i, n)| product(&db, n, &format!("47800000002{i}"))).collect();
    let g = db.create_quick_group("Non").unwrap();
    for id in &ids {
        db.add_quick_item(&g, id).unwrap();
    }
    let names = |db: &Database| db.list_quick_items(&g).unwrap().into_iter().map(|i| i.name).collect::<Vec<_>>();
    assert_eq!(names(&db), ["A non", "B non", "C non", "D non"]);
    db.move_quick_item_to(&g, &ids[3], 0).unwrap();
    assert_eq!(names(&db), ["D non", "A non", "B non", "C non"]);
    db.move_quick_item_to(&g, &ids[3], 2).unwrap();
    assert_eq!(names(&db), ["A non", "B non", "D non", "C non"]);
    db.move_quick_item_to(&g, &ids[0], 99).unwrap();
    assert_eq!(names(&db), ["B non", "D non", "C non", "A non"]);
    let e = product(&db, "E non", "478000000030");
    db.add_quick_item(&g, &e).unwrap();
    assert_eq!(names(&db).last().map(String::as_str), Some("E non"));
    assert!(db.move_quick_item_to(&g, "missing", 0).is_err());
    let g2 = db.create_quick_group("Sut").unwrap();
    db.add_quick_item(&g2, &ids[0]).unwrap();
    db.move_quick_item_to(&g, &ids[0], 0).unwrap();
    assert_eq!(db.list_quick_items(&g2).unwrap().len(), 1);
}
