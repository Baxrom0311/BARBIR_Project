//! Per-shop profile: everything that differs between customers (fiscal mode, feature switches).
//! Stored as one JSON document in `settings` so it can later be delivered signed from the server.
use crate::db::Database;
use serde::{Deserialize, Serialize};

pub const KEY_PROFILE: &str = "shop_profile";

/// Bumped whenever a profile is stored, so the UI can refresh its summary without polling the DB.
static VERSION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub fn version() -> u64 {
    VERSION.load(std::sync::atomic::Ordering::Relaxed)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FiscalConfig {
    /// "off" (no fiscalization) or a provider id, e.g. "mock".
    pub provider: String,
    /// Taxpayer id (INN/STIR) printed on fiscal receipts.
    pub tin: String,
    pub cash_register_id: String,
}

impl Default for FiscalConfig {
    fn default() -> Self {
        Self { provider: "off".into(), tin: String::new(), cash_register_id: String::new() }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShopProfile {
    pub fiscal: FiscalConfig,
    /// Asl Belgisi (DataMatrix) enforcement for marked products.
    pub enforce_marking: bool,
}

impl Default for ShopProfile {
    fn default() -> Self {
        Self { fiscal: FiscalConfig::default(), enforce_marking: true }
    }
}

impl ShopProfile {
    /// Unknown/corrupt JSON falls back to defaults so a bad profile can never stop the POS.
    pub fn load(db: &Database) -> Self {
        db.get_setting(KEY_PROFILE)
            .ok()
            .flatten()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, db: &Database) -> Result<(), String> {
        let raw = serde_json::to_string(self).map_err(|e| e.to_string())?;
        db.set_setting(KEY_PROFILE, &raw).map_err(|e| e.to_string())?;
        // keep the existing marking switch in sync (the sale path reads this key)
        db.set_setting("enforce_marking", if self.enforce_marking { "true" } else { "false" })
            .map_err(|e| e.to_string())?;
        VERSION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }

    /// One-line, user-facing description for the settings screen.
    pub fn summary(&self) -> String {
        let fiscal = match self.fiscal.provider.as_str() {
            "off" => "o'chiq".to_string(),
            "mock" => "sinov rejimi".to_string(),
            other => other.to_string(),
        };
        let tin = if self.fiscal.tin.is_empty() { String::new() } else { format!(" (INN {})", self.fiscal.tin) };
        let marking = if self.enforce_marking { "majburiy" } else { "o'chiq" };
        format!("Fiskal: {fiscal}{tin}  •  Markirovka (Asl Belgisi): {marking}")
    }

    /// [`Self::summary`] plus, for fiscal shops, how many active products still lack an MXIK code.
    pub fn settings_summary(&self, db: &Database) -> String {
        let mut text = self.summary();
        if self.fiscal.provider != "off" {
            if let Ok(n) = db.count_active_products_without_mxik() {
                text.push_str(&format!("  •  MXIK kodi yo'q tovarlar: {n} ta"));
            }
        }
        text
    }

    /// Applies a profile received from the server/admin. Rejects unknown fiscal providers.
    pub fn apply_json(db: &Database, raw: &str) -> Result<Self, String> {
        let p: ShopProfile = serde_json::from_str(raw).map_err(|e| format!("Profil JSON xato: {e}"))?;
        if !crate::fiscal::is_known_provider(&p.fiscal.provider) {
            return Err(format!("Noma'lum fiskal provayder: {}", p.fiscal.provider));
        }
        p.save(db)?;
        Ok(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_summary_counts_active_products_without_mxik_only_when_fiscal() {
        let db = Database::open_in_memory().unwrap();
        let add = |barcode: &str| {
            db.upsert_product(crate::db::products::UpsertProductInput {
                id: None, name: format!("Tovar {barcode}"), barcode: barcode.into(), pack_barcode: None,
                category: "Ichimliklar".into(), pack_qty: 1, stock_qty: 1, min_stock_qty: 0,
                cost_price: 1, sale_price: 2, pack_sale_price: None, is_marked: false,
            })
            .unwrap()
            .id
        };
        let (coded, _bare, gone) = (add("111"), add("222"), add("333"));
        let tax = crate::db::product_tax::ProductTax::parse("02202001001000000", "", "").unwrap();
        db.set_product_tax(&coded, &tax).unwrap();
        db.delete_product(&gone).unwrap();

        let mut p = ShopProfile::default();
        assert_eq!(p.settings_summary(&db), p.summary(), "fiscal off: no MXIK nagging");
        p.fiscal.provider = "mock".into();
        assert!(p.settings_summary(&db).ends_with("MXIK kodi yo'q tovarlar: 1 ta"), "{}", p.settings_summary(&db));
    }

    #[test]
    fn defaults_roundtrip_corrupt_and_validation() {
        let db = Database::open_in_memory().unwrap();
        assert_eq!(ShopProfile::load(&db), ShopProfile::default());
        let p = ShopProfile::apply_json(&db, r#"{"fiscal":{"provider":"mock","tin":"123"},"enforce_marking":false}"#).unwrap();
        assert_eq!(ShopProfile::load(&db), p);
        assert_eq!(db.get_setting("enforce_marking").unwrap().as_deref(), Some("false"));
        assert!(ShopProfile::apply_json(&db, r#"{"fiscal":{"provider":"nope"}}"#).is_err());
        assert_eq!(p.summary(), "Fiskal: sinov rejimi (INN 123)  •  Markirovka (Asl Belgisi): o'chiq");
        assert!(ShopProfile::apply_json(&db, "not json").is_err());
        db.set_setting(KEY_PROFILE, "{broken").unwrap();
        assert_eq!(ShopProfile::load(&db), ShopProfile::default());
    }
}
