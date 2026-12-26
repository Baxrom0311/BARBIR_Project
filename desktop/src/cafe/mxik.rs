//! "Umumiy ovqatlanish MXIK" helper for the cafe menu: the owner gives a dish category a default MXIK (IKPU) code and
//! applies it to the menu dishes of that category that have no code yet; the menu admin warns (never blocks) about
//! menu dishes without a code while fiscal receipts are on.
//!
//! Codes live in the existing per-product `product_tax` side table (local, like the product form's "Soliq
//! ma'lumotlari"); the category defaults are one local setting ([`KEY_CATEGORY_MXIK`], JSON map category -> code).
//! Validation is the product form's: 17 digits or empty ([`ProductTax::parse`]).
//!
//! Guidance (research 2026-12): Uzbek catering uses broad classifier groups. We only know the GROUP prefixes for sure,
//! so the UI shows them as hints and the owner pastes the exact 17-digit code from tasnif.soliq.uz. The one complete
//! code the research found is the fast-food set code [`COMBO_MXIK`] (unit "dona (to'plam)"), still labelled
//! "tekshiring" in the UI.
use crate::db::product_tax::{ProductTax, DEFAULT_VAT_PERCENT};
use crate::db::{Database, DbResult};
use rusqlite::params;
use std::collections::BTreeMap;

/// Local setting: `{"<category>": "<17-digit code>"}`.
pub const KEY_CATEGORY_MXIK: &str = "cafe_category_mxik";

/// Verified catering group prefixes (NOT full codes): `(prefix, meaning)`.
pub const CATERING_GROUPS: [(&str, &str); 3] = [
    ("10202001", "asosiy menyu taomlari"),
    ("10202002", "boshqa xizmatlar"),
    ("10202003", "keytering / banket"),
];

/// Fast-food set ("fast-fud", unit "dona (to'plam)"): the only complete code from the research — verify it.
pub const COMBO_MXIK: &str = "10202001002000000";
pub const COMBO_UNIT_LABEL: &str = "dona (to'plam)";

/// One dish category of the menu in the helper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MxikCategoryRow {
    /// As stored on the products ('' = no category).
    pub category: String,
    /// Menu dishes in it.
    pub dishes: i64,
    /// Of which without an MXIK code.
    pub missing: i64,
    /// The saved default ('' = none).
    pub default_code: String,
}

/// A menu dish without an MXIK code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuDishWithoutMxik {
    pub product_id: String,
    pub name: String,
    pub category: String,
}

/// The guidance line shown above the category list.
pub fn guidance_text() -> String {
    let groups: Vec<String> = CATERING_GROUPS.iter().map(|(p, m)| format!("{p}… {m}")).collect();
    format!(
        "Umumiy ovqatlanish guruhlari: {}. To'liq 17 xonali kodni tasnif.soliq.uz dan oling. Kombo / fast-fud to'plam: {COMBO_MXIK} ({COMBO_UNIT_LABEL}) — tekshiring.",
        groups.join(", ")
    )
}

/// Visible, active menu products (same rule as the kassa tiles).
const MENU_WHERE: &str = "p.is_active = 1 AND COALESCE(m.is_visible, 1) = 1";

impl Database {
    /// Saved category defaults (missing / broken setting = none).
    pub fn cafe_category_mxik_defaults(&self) -> BTreeMap<String, String> {
        self.get_setting(KEY_CATEGORY_MXIK)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str::<BTreeMap<String, String>>(&raw).ok())
            .unwrap_or_default()
    }

    /// Saves (or with an empty code removes) the default code of a category. The code is validated like the product
    /// form's MXIK field; the error text is the user-facing Uzbek message.
    pub fn cafe_set_category_mxik(&self, category: &str, code: &str) -> DbResult<String> {
        let code = ProductTax::parse(code, "", "")?.mxik;
        let mut map = self.cafe_category_mxik_defaults();
        let category = category.trim().to_string();
        if code.is_empty() {
            map.remove(&category);
        } else {
            map.insert(category, code.clone());
        }
        self.set_setting(KEY_CATEGORY_MXIK, &serde_json::to_string(&map)?)?;
        Ok(code)
    }

    /// Menu categories (kassa order) with dish counts, missing codes and the saved default.
    pub fn cafe_mxik_overview(&self) -> DbResult<Vec<MxikCategoryRow>> {
        let defaults = self.cafe_category_mxik_defaults();
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT p.category, COUNT(*), SUM(CASE WHEN COALESCE(t.mxik, '') = '' THEN 1 ELSE 0 END)
                 FROM products p
                 LEFT JOIN cafe_menu_items m ON m.product_id = p.id
                 LEFT JOIN product_tax t ON t.product_id = p.id
                 WHERE {MENU_WHERE}
                 GROUP BY p.category
                 ORDER BY p.category COLLATE NOCASE"
            ))?;
            let rows = stmt
                .query_map([], |r| {
                    let category: String = r.get(0)?;
                    Ok(MxikCategoryRow {
                        default_code: defaults.get(category.trim()).cloned().unwrap_or_default(),
                        category,
                        dishes: r.get(1)?,
                        missing: r.get::<_, Option<i64>>(2)?.unwrap_or(0),
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Menu dishes without an MXIK code (by category, then name).
    pub fn cafe_menu_without_mxik(&self) -> DbResult<Vec<MenuDishWithoutMxik>> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT p.id, p.name, p.category
                 FROM products p
                 LEFT JOIN cafe_menu_items m ON m.product_id = p.id
                 LEFT JOIN product_tax t ON t.product_id = p.id
                 WHERE {MENU_WHERE} AND COALESCE(t.mxik, '') = ''
                 ORDER BY p.category COLLATE NOCASE, p.name COLLATE NOCASE"
            ))?;
            let rows = stmt
                .query_map([], |r| Ok(MenuDishWithoutMxik { product_id: r.get(0)?, name: r.get(1)?, category: r.get(2)? }))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Gives every menu dish of `category` that has NO MXIK code the given code (validated: 17 digits). Dishes that
    /// already have a code are never touched; an existing tax row keeps its package code and VAT. One transaction.
    /// Returns the ids that got the code.
    pub fn cafe_apply_category_mxik(&self, category: &str, code: &str) -> DbResult<Vec<String>> {
        let code = ProductTax::parse(code, "", "")?.mxik;
        if code.is_empty() {
            return Err(crate::db::DbError::Validation("MXIK kodini kiriting (17 ta raqam)".into()));
        }
        let category = category.to_string();
        self.with_conn(|conn| {
            let tx = conn.transaction()?;
            let ids: Vec<String> = {
                let mut stmt = tx.prepare(&format!(
                    "SELECT p.id FROM products p
                     LEFT JOIN cafe_menu_items m ON m.product_id = p.id
                     LEFT JOIN product_tax t ON t.product_id = p.id
                     WHERE {MENU_WHERE} AND p.category = ?1 AND COALESCE(t.mxik, '') = ''
                     ORDER BY p.name COLLATE NOCASE"
                ))?;
                let rows = stmt.query_map(params![category], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
                rows
            };
            for id in &ids {
                tx.execute(
                    "INSERT INTO product_tax (product_id, mxik, package_code, vat_percent) VALUES (?1, ?2, '', ?3)
                     ON CONFLICT(product_id) DO UPDATE SET mxik = excluded.mxik",
                    params![id, code, DEFAULT_VAT_PERCENT],
                )?;
            }
            tx.commit()?;
            Ok(ids)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cafe::menu::CafeMenuItemInput;
    use crate::db::products::UpsertProductInput;

    const CODE: &str = "10202001001000000";

    fn product(db: &Database, name: &str, barcode: &str, category: &str) -> String {
        db.upsert_product(UpsertProductInput {
            id: None,
            name: name.into(),
            barcode: barcode.into(),
            pack_barcode: None,
            category: category.into(),
            pack_qty: 1,
            stock_qty: 0,
            min_stock_qty: 0,
            cost_price: 1_000,
            sale_price: 3_000,
            pack_sale_price: None,
            is_marked: false,
        })
        .expect("product")
        .id
    }

    #[test]
    fn guidance_lists_only_verified_prefixes_and_the_combo_code() {
        let text = guidance_text();
        for (prefix, _) in CATERING_GROUPS {
            assert!(text.contains(prefix), "{text}");
        }
        assert!(text.contains(COMBO_MXIK) && text.contains("tekshiring"), "{text}");
        assert_eq!(COMBO_MXIK.len(), 17);
        assert!(ProductTax::parse(COMBO_MXIK, "", "").is_ok());
    }

    #[test]
    fn category_default_is_validated_saved_and_cleared() {
        let db = Database::open_in_memory().expect("db");
        assert!(db.cafe_set_category_mxik("Taomlar", "1020").is_err(), "not 17 digits");
        assert!(db.cafe_set_category_mxik("Taomlar", "1020200100100000x").is_err());
        assert_eq!(db.cafe_set_category_mxik("Taomlar", &format!(" {CODE} ")).expect("save"), CODE);
        assert_eq!(db.cafe_category_mxik_defaults().get("Taomlar").map(String::as_str), Some(CODE));
        db.cafe_set_category_mxik("Taomlar", "").expect("clear");
        assert!(db.cafe_category_mxik_defaults().is_empty());
    }

    #[test]
    fn clearing_the_default_returns_an_empty_code_so_the_screen_skips_apply() {
        // "Qo'llash" with an empty field: the callback sees the empty saved code and only says
        // "Standart kod o'chirildi"; applying an empty code would be refused.
        let db = Database::open_in_memory().expect("db");
        db.cafe_set_category_mxik("Taomlar", CODE).expect("save");
        assert_eq!(db.cafe_set_category_mxik("Taomlar", "  ").expect("clear"), "");
        assert!(db.cafe_category_mxik_defaults().is_empty());
        assert!(db.cafe_apply_category_mxik("Taomlar", "").is_err(), "apply needs a code");
    }

    #[test]
    fn apply_fills_only_menu_dishes_without_a_code() {
        let db = Database::open_in_memory().expect("db");
        let lavash = product(&db, "Lavash", "4780000401001", "Taomlar");
        let shawarma = product(&db, "Shaurma", "4780000401002", "Taomlar");
        let hidden = product(&db, "Pishloq", "4780000401003", "Taomlar");
        let cola = product(&db, "Cola", "4780000401004", "Ichimliklar");
        db.cafe_menu_upsert(&CafeMenuItemInput { product_id: hidden.clone(), is_visible: false, ..Default::default() })
            .expect("hide");
        // Shaurma already has its own code (and a custom VAT): never overwritten.
        let own = ProductTax::parse("10202001009000000", "1", "0").expect("tax");
        db.set_product_tax(&shawarma, &own).expect("own code");
        // Lavash has a tax row without a code: keeps its package code / VAT.
        db.set_product_tax(&lavash, &ProductTax::parse("", "7", "15").expect("tax")).expect("row");

        let missing: Vec<String> = db.cafe_menu_without_mxik().expect("missing").into_iter().map(|d| d.name).collect();
        assert_eq!(missing, vec!["Cola".to_string(), "Lavash".to_string()], "hidden products are not menu dishes");
        let overview = db.cafe_mxik_overview().expect("overview");
        let taomlar = overview.iter().find(|r| r.category == "Taomlar").expect("row");
        assert_eq!((taomlar.dishes, taomlar.missing), (2, 1));

        assert!(db.cafe_apply_category_mxik("Taomlar", "").is_err());
        assert!(db.cafe_apply_category_mxik("Taomlar", "123").is_err());
        let updated = db.cafe_apply_category_mxik("Taomlar", CODE).expect("apply");
        assert_eq!(updated, vec![lavash.clone()]);
        let lt = db.get_product_tax(&lavash).expect("read").expect("row");
        assert_eq!((lt.mxik.as_str(), lt.package_code.as_str(), lt.vat_percent), (CODE, "7", 15));
        assert_eq!(db.get_product_tax(&shawarma).expect("read"), Some(own));
        assert!(db.get_product_tax(&hidden).expect("read").is_none());
        assert!(db.get_product_tax(&cola).expect("read").is_none(), "other category untouched");
        // a second apply changes nothing
        assert!(db.cafe_apply_category_mxik("Taomlar", CODE).expect("again").is_empty());
        let names: Vec<String> = db.cafe_menu_without_mxik().expect("missing").into_iter().map(|d| d.name).collect();
        assert_eq!(names, vec!["Cola".to_string()]);
    }
}
