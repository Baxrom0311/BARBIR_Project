//! Optional per-product tax identifiers (MXIK/IKPU, package code, VAT %). Kept in a side table so
//! shops without fiscalization never see or need them, and the core product record stays unchanged.
use super::{Database, DbError, DbResult};
use rusqlite::{params, OptionalExtension};

pub const DEFAULT_VAT_PERCENT: i64 = 12;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductTax {
    pub mxik: String,
    pub package_code: String,
    pub vat_percent: i64,
}

impl Default for ProductTax {
    fn default() -> Self {
        Self { mxik: String::new(), package_code: String::new(), vat_percent: DEFAULT_VAT_PERCENT }
    }
}

impl ProductTax {
    /// Validates user input. MXIK is a 17-digit classifier code and the package code is numeric;
    /// both are optional (empty is allowed).
    pub fn parse(mxik: &str, package_code: &str, vat: &str) -> DbResult<Self> {
        let mxik = mxik.trim();
        let package_code = package_code.trim();
        if !mxik.is_empty() && !(mxik.len() == 17 && mxik.chars().all(|c| c.is_ascii_digit())) {
            return Err(DbError::Validation("MXIK kodi 17 ta raqamdan iborat bo'lishi kerak".into()));
        }
        if !package_code.is_empty() && !(package_code.len() <= 10 && package_code.chars().all(|c| c.is_ascii_digit())) {
            return Err(DbError::Validation("O'ram kodi faqat raqamlardan iborat bo'lishi kerak".into()));
        }
        let vat_percent = if vat.trim().is_empty() {
            DEFAULT_VAT_PERCENT
        } else {
            vat.trim()
                .parse::<i64>()
                .ok()
                .filter(|v| (0..=100).contains(v))
                .ok_or_else(|| DbError::Validation("QQS 0 dan 100 gacha bo'lishi kerak".into()))?
        };
        Ok(Self { mxik: mxik.into(), package_code: package_code.into(), vat_percent })
    }
}

impl Database {
    pub fn get_product_tax(&self, product_id: &str) -> DbResult<Option<ProductTax>> {
        self.with_conn(|c| {
            Ok(c.query_row(
                "SELECT mxik, package_code, vat_percent FROM product_tax WHERE product_id = ?1",
                params![product_id],
                |r| Ok(ProductTax { mxik: r.get(0)?, package_code: r.get(1)?, vat_percent: r.get(2)? }),
            )
            .optional()?)
        })
    }

    /// Active products the owner still has to give an MXIK code.
    pub fn count_active_products_without_mxik(&self) -> DbResult<i64> {
        self.with_conn(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM products p LEFT JOIN product_tax t ON t.product_id = p.id
                 WHERE p.is_active = 1 AND COALESCE(t.mxik, '') = ''",
                [],
                |r| r.get(0),
            )?)
        })
    }

    /// Saves the tax codes. When they changed and the product exists, its `updated_at` is bumped (strictly newer, so
    /// every other kassa's newer-wins rule takes it) and a `product_upsert` carrying the codes is queued in the same
    /// transaction: the cloud and the other kassas of the shop get them too.
    pub fn set_product_tax(&self, product_id: &str, tax: &ProductTax) -> DbResult<()> {
        self.with_conn(|c| {
            let tx = c.transaction()?;
            let old = tx
                .query_row(
                    "SELECT mxik, package_code, vat_percent FROM product_tax WHERE product_id = ?1",
                    params![product_id],
                    |r| Ok(ProductTax { mxik: r.get(0)?, package_code: r.get(1)?, vat_percent: r.get(2)? }),
                )
                .optional()?;
            tx.execute(
                "INSERT INTO product_tax (product_id, mxik, package_code, vat_percent) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(product_id) DO UPDATE SET mxik = excluded.mxik,
                     package_code = excluded.package_code, vat_percent = excluded.vat_percent",
                params![product_id, tax.mxik, tax.package_code, tax.vat_percent],
            )?;
            if old.as_ref() != Some(tax) {
                let sql = format!("SELECT {} FROM products WHERE id = ?1", super::products::PRODUCT_SELECT_COLS);
                let product = tx.query_row(&sql, params![product_id], super::products::map_product_row).optional()?;
                if let Some(mut p) = product {
                    p.updated_at = super::profile_sync::local_stamp(&p.updated_at);
                    tx.execute("UPDATE products SET updated_at = ?1 WHERE id = ?2", params![p.updated_at, product_id])?;
                    super::products::enqueue_product_upsert(&tx, None, &p)?;
                }
            }
            tx.commit()?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_validates_and_defaults() {
        let t = ProductTax::parse(" 02202001001000000 ", "1234", "").unwrap();
        assert_eq!(t.mxik, "02202001001000000");
        assert_eq!(t.vat_percent, DEFAULT_VAT_PERCENT);
        assert_eq!(ProductTax::parse("", "", "0").unwrap().vat_percent, 0);
        assert!(ProductTax::parse("123", "", "").is_err());
        assert!(ProductTax::parse("0220200100100000a", "", "").is_err());
        assert!(ProductTax::parse("", "12ab", "").is_err());
        assert!(ProductTax::parse("", "", "101").is_err());
        assert!(ProductTax::parse("", "", "x").is_err());
    }

    #[test]
    fn roundtrip_and_update() {
        let db = Database::open_in_memory().unwrap();
        assert!(db.get_product_tax("p1").unwrap().is_none());
        let t = ProductTax::parse("02202001001000000", "1", "12").unwrap();
        db.set_product_tax("p1", &t).unwrap();
        assert_eq!(db.get_product_tax("p1").unwrap().unwrap(), t);
        let t2 = ProductTax::parse("", "", "0").unwrap();
        db.set_product_tax("p1", &t2).unwrap();
        assert_eq!(db.get_product_tax("p1").unwrap().unwrap(), t2);
    }
}
