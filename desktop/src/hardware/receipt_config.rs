//! Receipt (chek) layout settings, editable from Ombor -> Hisobotlar -> Sozlamalar.
use super::text_enc::TextEnc;
use crate::db::Database;

pub const KEY_PAPER: &str = "receipt_paper_width";
pub const KEY_FOOTER: &str = "receipt_footer";
pub const KEY_ADDRESS: &str = "receipt_address";
pub const KEY_TAGLINE: &str = "receipt_tagline";
pub const KEY_COPIES: &str = "receipt_copies";
pub const KEY_CUT: &str = "receipt_cut";
pub const KEY_ENCODING: &str = "receipt_encoding";
pub const KEY_DRAWER: &str = "receipt_drawer";
pub const KEY_AUTO_PRINT: &str = "receipt_auto_print";
pub const KEY_PRINTER: &str = "printer_name";
/// "false" turns off the small refund QR (sale id) at the bottom of sale receipts; on by default.
pub const KEY_REFUND_QR: &str = "receipt_refund_qr";
pub const DEFAULT_FOOTER: &str = "Xaridingiz uchun rahmat!";

#[derive(Debug, Clone, PartialEq)]
pub struct ReceiptConfig {
    /// Paper width in mm: 58 or 80.
    pub paper_mm: u32,
    pub footer: String,
    pub address: String,
    /// Optional line under the shop name on every printed slip. Empty = no line.
    pub tagline: String,
    pub copies: u32,
    pub cut: bool,
    pub encoding: TextEnc,
    /// Kick the cash drawer (ESC p) after each receipt.
    pub drawer: bool,
    /// Print right after a sale. Default off: the cashier presses the "Chop" button.
    pub auto_print: bool,
    /// This kassa's number (1..99): receipts show `K<n>-<number>`. Stored as the `kassa_no` setting.
    pub kassa_no: i64,
    /// Print the scannable refund QR (sale id) on sale receipts. Opt-out: setting `receipt_refund_qr` = `false`.
    pub refund_qr: bool,
}

impl Default for ReceiptConfig {
    fn default() -> Self {
        Self { paper_mm: 80, footer: DEFAULT_FOOTER.into(), address: String::new(), tagline: String::new(), copies: 1, cut: true, encoding: TextEnc::Translit, drawer: false, auto_print: true, kassa_no: 1, refund_qr: true }
    }
}

impl ReceiptConfig {
    /// Characters per line for the standard 12x24 font.
    pub fn width_chars(&self) -> usize {
        if self.paper_mm == 58 { 32 } else { 42 }
    }

    pub fn load(db: &Database) -> Self {
        let get = |k: &str| db.get_setting(k).ok().flatten();
        let d = Self::default();
        Self {
            paper_mm: get(KEY_PAPER).and_then(|v| v.trim().parse().ok()).filter(|v| *v == 58 || *v == 80).unwrap_or(d.paper_mm),
            footer: get(KEY_FOOTER).map(|v| v.trim().to_string()).unwrap_or(d.footer),
            address: get(KEY_ADDRESS).map(|v| v.trim().to_string()).unwrap_or(d.address),
            tagline: get(KEY_TAGLINE).map(|v| v.trim().to_string()).unwrap_or(d.tagline),
            copies: get(KEY_COPIES).and_then(|v| v.trim().parse().ok()).map(|v: u32| v.clamp(1, 3)).unwrap_or(d.copies),
            cut: get(KEY_CUT).map(|v| v != "false").unwrap_or(d.cut),
            encoding: get(KEY_ENCODING).map(|v| TextEnc::from_setting(&v)).unwrap_or(d.encoding),
            drawer: get(KEY_DRAWER).map(|v| v == "true").unwrap_or(d.drawer),
            auto_print: get(KEY_AUTO_PRINT).map(|v| v == "true").unwrap_or(d.auto_print),
            kassa_no: db.kassa_no(),
            refund_qr: get(KEY_REFUND_QR).map(|v| v.trim() != "false").unwrap_or(d.refund_qr),
        }
    }

    /// Kassa number must be 1..=99.
    pub fn with_kassa_no(mut self, kassa_no: i64) -> Result<Self, String> {
        if !(1..=crate::db::remote::MAX_KASSA_NO).contains(&kassa_no) {
            return Err("Kassa raqami 1 dan 99 gacha bo'lishi kerak".into());
        }
        self.kassa_no = kassa_no;
        Ok(self)
    }

    /// Validates the settings without touching the database (used by "Test chek" and by `save`).
    #[allow(clippy::too_many_arguments)]
    pub fn validate(paper: &str, footer: &str, address: &str, copies: &str, cut: bool, encoding: &str, drawer: bool, auto_print: bool) -> Result<Self, String> {
        let paper_mm: u32 = paper.trim().parse().map_err(|_| "Qog'oz kengligi 58 yoki 80 bo'lishi kerak".to_string())?;
        if paper_mm != 58 && paper_mm != 80 {
            return Err("Qog'oz kengligi 58 yoki 80 mm bo'lishi kerak".into());
        }
        let copies: u32 = copies.trim().parse().map_err(|_| "Nusxa soni 1 dan 3 gacha bo'lishi kerak".to_string())?;
        if !(1..=3).contains(&copies) {
            return Err("Nusxa soni 1 dan 3 gacha bo'lishi kerak".into());
        }
        let footer = footer.trim();
        let address = address.trim();
        if footer.chars().count() > 60 {
            return Err("Oxirgi qator 60 belgidan oshmasligi kerak".into());
        }
        if address.chars().count() > 60 {
            return Err("Manzil 60 belgidan oshmasligi kerak".into());
        }
        Ok(Self { paper_mm, footer: footer.to_string(), address: address.to_string(), tagline: String::new(), copies, cut, encoding: TextEnc::from_setting(encoding), drawer, auto_print, kassa_no: 1, refund_qr: true })
    }

    /// Writes every setting (and the printer name, when given) in ONE transaction: all or nothing.
    pub fn store(&self, db: &Database, printer: Option<&str>) -> Result<(), String> {
        let b = |v: bool| if v { "true" } else { "false" };
        let mut rows: Vec<(&str, String)> = vec![
            (KEY_PAPER, self.paper_mm.to_string()),
            (KEY_FOOTER, self.footer.clone()),
            (KEY_ADDRESS, self.address.clone()),
            (KEY_COPIES, self.copies.to_string()),
            (KEY_CUT, b(self.cut).to_string()),
            (KEY_ENCODING, self.encoding.as_setting().to_string()),
            (KEY_DRAWER, b(self.drawer).to_string()),
            (KEY_AUTO_PRINT, b(self.auto_print).to_string()),
            (crate::db::remote::SETTING_KASSA_NO, self.kassa_no.clamp(1, crate::db::remote::MAX_KASSA_NO).to_string()),
        ];
        if let Some(p) = printer {
            rows.push((KEY_PRINTER, p.to_string()));
        }
        db.with_conn(|conn| {
            let tx = conn.transaction()?;
            for (k, v) in &rows {
                tx.execute(
                    "INSERT INTO settings (key, value) VALUES (?1, ?2)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    rusqlite::params![k, v],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
        .map_err(|e| e.to_string())
    }

    /// Validates and stores the settings (the screen uses `validate` + `store`; this is the one-call form).
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub fn save(db: &Database, paper: &str, footer: &str, address: &str, copies: &str, cut: bool, encoding: &str, drawer: bool, auto_print: bool) -> Result<Self, String> {
        let cfg = Self::validate(paper, footer, address, copies, cut, encoding, drawer, auto_print)?;
        cfg.store(db, None)?;
        Ok(cfg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_save_and_validation() {
        let db = Database::open_in_memory().unwrap();
        assert_eq!(ReceiptConfig::load(&db), ReceiptConfig::default());
        let saved = ReceiptConfig::save(&db, "58", " Rahmat! ", "Toshkent", "2", false, "cp866", true, true).unwrap();
        assert_eq!(saved.width_chars(), 32);
        let loaded = ReceiptConfig::load(&db);
        assert_eq!(loaded, saved);
        assert_eq!(loaded.footer, "Rahmat!");
        assert!(!loaded.cut && loaded.copies == 2 && loaded.drawer && loaded.auto_print);
        assert!(ReceiptConfig::default().auto_print, "the kassa screen has no receipt preview/print button: print automatically");
        assert_eq!(loaded.encoding, TextEnc::Cp866);
        assert!(ReceiptConfig::save(&db, "70", "", "", "1", true, "translit", false, false).is_err());
        assert!(ReceiptConfig::save(&db, "80", "", "", "9", true, "translit", false, false).is_err());
        assert!(ReceiptConfig::save(&db, "80", &"x".repeat(61), "", "1", true, "translit", false, false).is_err());
        // rejected input must not have changed the stored values
        assert_eq!(ReceiptConfig::load(&db), saved);
    }
}

/// Printer name validation shared by the settings screen.
pub fn validate_printer_name(name: &str) -> Result<String, String> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 80 || n.chars().any(|c| c.is_control()) {
        return Err("Printer nomi bo'sh bo'lmasligi va 80 belgidan oshmasligi kerak".into());
    }
    Ok(n.to_string())
}
