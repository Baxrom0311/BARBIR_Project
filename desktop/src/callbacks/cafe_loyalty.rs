//! Bonus / keshbek (4-bosqich) — UI callbacklari: kassadagi "Bonus" tugmasi va telefon oynasi, jamiga bonus
//! chegirmasi, sozlash oynasidagi keshbek sozlamalari. DB va qoidalar: `cafe/loyalty.rs`.
//!
//! Do'kon rejimida yoki "Bonus (keshbek)" moduli o'chiq bo'lsa hammasi inert: [`bonus_for`] 0 qaytaradi (bazaga so'rov
//! yo'q), [`checkout_use`] `None`, `CafeLoyalty.enabled = false` (tugma ko'rinmaydi).
use crate::cafe::features::{MAX_LOYALTY_MIN_SALE, MAX_LOYALTY_PCT};
use crate::cafe::loyalty::{self, LoyaltyUse};
use crate::cafe::CafeFeatures;
use crate::callbacks::cafe::features;
use crate::*;
use std::collections::HashMap;

/// Chekka biriktirilgan mijoz: normallashgan telefon va "bonus bilan to'lash" tanlovi.
#[derive(Clone, Debug, PartialEq)]
struct Attached {
    phone: String,
    use_bonus: bool,
}

thread_local! {
    /// Chek sloti -> biriktirilgan mijoz. Chek yopilganda keyingi slotlar suriladi (buyurtma turlari bilan bir xil).
    static SLOTS: RefCell<HashMap<usize, Attached>> = RefCell::new(HashMap::new());
    /// Oynada terilayotgan telefon (9 ta raqam, +998 siz).
    static DIGITS: RefCell<String> = RefCell::new(String::new());
}

fn module_on(f: &CafeFeatures) -> bool {
    f.loyalty_on()
}

fn attached(slot: usize) -> Option<Attached> {
    SLOTS.with(|s| s.borrow().get(&slot).cloned())
}

// ------------------------------------------------------------------ ilgaklar (boshqa modullar chaqiradi)

/// Faol chekda bonus bilan to'lanadigan summa: `base` = savat jami − qo'lda chegirma (xizmat haqisiz).
/// Do'kon / modul o'chiq / mijoz biriktirilmagan / "bonus bilan to'lash" tanlanmagan -> 0 (bazaga so'rovsiz).
pub(crate) fn bonus_for(st: &AppState, base: i64) -> i64 {
    let Some(a) = attached(st.active_slot) else { return 0 };
    if !a.use_bonus {
        return 0;
    }
    let f = features(&st.db);
    let Some(settings) = loyalty::LoyaltySettings::from_features(&f) else { return 0 };
    // Spendable balance (offline: this kassa's unsynced credits excluded) — checkout re-checks the same number.
    let spendable = st.db.loyalty_balance_spendable(&a.phone).map(|(_, s)| s).unwrap_or(0);
    loyalty::spend_cap(spendable, base, settings.max_share_pct)
}

/// `CafeOrderMeta.loyalty`: biriktirilgan mijoz va shu chekda sarflanadigan bonus (`bonus_for` bilan bir xil son).
pub(crate) fn checkout_use(st: &AppState, spend: i64) -> Option<LoyaltyUse> {
    if !module_on(&features(&st.db)) {
        return None;
    }
    let a = attached(st.active_slot)?;
    Some(LoyaltyUse { phone: a.phone, spend_uzs: spend.max(0) })
}

/// `refresh_cart_ui` dan: "Bonus" tugmasi matni va jamidagi "Bonus" qatori.
pub(crate) fn refresh_ui(ui: &MainWindow, st: &AppState, bonus: i64) {
    let g = ui.global::<CafeLoyalty>();
    let a = if g.get_enabled() { attached(st.active_slot) } else { None };
    match a {
        Some(a) => {
            g.set_attached(true);
            g.set_using(a.use_bonus);
            g.set_chip_text(short_phone(&a.phone).into());
        }
        None => {
            g.set_attached(false);
            g.set_using(false);
            g.set_chip_text("".into());
        }
    }
    g.set_bonus_text(if bonus > 0 { format!("-{} so'm", format_uzs(bonus)) } else { String::new() }.into());
}

/// Sotuvdan keyin: "QAYTIM / TO'LANDI" kartasiga bonus ma'lumoti. Bonussiz sotuv -> hech narsa.
pub(crate) fn after_sale(ui: &MainWindow, sale: &SaleRecord) {
    let Some(r) = sale.cafe.as_ref().and_then(|o| o.loyalty.as_ref()) else { return };
    let mut parts: Vec<String> = Vec::new();
    if r.spent > 0 {
        parts.push(format!("Bonus -{}", format_uzs(r.spent)));
    }
    if r.earned > 0 {
        parts.push(format!("Bonus +{}", format_uzs(r.earned)));
    }
    parts.push(format!("qoldiq {}", format_uzs(r.balance)));
    ui.set_done_info(format!("{} · {}", ui.get_done_info(), parts.join(" · ")).into());
}

/// `callbacks/cafe.rs::forget_slot_notes` dan: chek yopildi (sotuv / bekor / tozalash). `carts_before > 1` bo'lsa
/// slot o'chirilgan (keyingilari bittaga chapga suriladi), aks holda yagona chek tozalangan.
pub(crate) fn on_slot_closed(slot: usize, carts_before: usize) {
    SLOTS.with(|s| {
        let mut map = s.borrow_mut();
        map.remove(&slot);
        if carts_before > 1 {
            let shifted: HashMap<usize, Attached> =
                map.drain().map(|(k, v)| (if k > slot { k - 1 } else { k }, v)).collect();
            *map = shifted;
        }
    });
}

/// Stol yo'llari (`cafe_tables.rs`): slotga boshqa stol yuklandi / stol saqlanib savat bo'shatildi / stol
/// buyurtmasi bekor qilindi. Slot o'z joyida qoladi (surilmaydi), faqat undagi mijoz tushadi — aks holda Stol 7
/// Stol 5 mijozining bonusi bilan to'lanib ketardi.
pub(crate) fn forget_slot(slot: usize) {
    SLOTS.with(|s| {
        s.borrow_mut().remove(&slot);
    });
}

/// `callbacks/cafe.rs::forget_all_notes` dan (kirish / smena): hech kim biriktirilmagan.
pub(crate) fn forget_all() {
    SLOTS.with(|s| s.borrow_mut().clear());
}

/// `callbacks/cafe.rs::apply_features_to_ui` dan.
pub(crate) fn apply_features(ui: &MainWindow, f: &CafeFeatures) {
    let on = module_on(f);
    let g = ui.global::<CafeLoyalty>();
    g.set_enabled(on);
    if !on {
        g.set_popup_open(false);
        g.set_attached(false);
        g.set_using(false);
        g.set_chip_text("".into());
        g.set_bonus_text("".into());
    }
}

/// Sozlash oynasi: qoralama qiymatlari (modul switchi + 3 ta son).
pub(crate) fn render_draft(ui: &MainWindow, f: &CafeFeatures) {
    let g = ui.global::<CafeLoyalty>();
    g.set_module_on(f.is_cafe() && f.loyalty);
    g.set_pct(f.loyalty_pct.min(MAX_LOYALTY_PCT) as i32);
    g.set_min_sale(i32::try_from(f.loyalty_min_sale.clamp(0, MAX_LOYALTY_MIN_SALE)).unwrap_or(0));
    g.set_max_share(f.loyalty_max_share_pct.min(100) as i32);
}

/// Sozlash oynasidagi sonlarni qoralamaga yozadi (`draft_with_fields`).
pub(crate) fn read_fields(ui: &MainWindow, f: &mut CafeFeatures) {
    let g = ui.global::<CafeLoyalty>();
    f.loyalty_pct = u32::try_from(g.get_pct()).unwrap_or(0).min(MAX_LOYALTY_PCT);
    f.loyalty_min_sale = i64::from(g.get_min_sale()).clamp(0, MAX_LOYALTY_MIN_SALE);
    f.loyalty_max_share_pct = u32::try_from(g.get_max_share()).unwrap_or(0).min(100);
}

// ------------------------------------------------------------------ oyna

/// "+998 90 123 45 67" -> "90 123 45 67".
fn short_phone(phone: &str) -> String {
    phone.strip_prefix("+998 ").unwrap_or(phone).to_string()
}

/// 9 ta raqam -> "90 123 45 67" (kamroq bo'lsa shuncha).
pub(crate) fn format_digits(d: &str) -> String {
    let mut out = String::with_capacity(12);
    for (i, c) in d.chars().enumerate() {
        if matches!(i, 2 | 5 | 7) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// Telefon tugmalari: raqam qo'shadi (9 tagacha), "back" o'chiradi, "clear" tozalaydi.
pub(crate) fn apply_key(digits: &str, key: &str) -> String {
    let mut d = digits.to_string();
    match key {
        "back" => {
            d.pop();
        }
        "clear" => d.clear(),
        k if k.len() == 1 && k.chars().all(|c| c.is_ascii_digit()) => {
            if d.len() < 9 {
                d.push_str(k);
            }
        }
        _ => {}
    }
    d
}

/// Oynani terilgan raqamga qarab yangilaydi: 9 ta raqam bo'lsa balans va shu chekdagi eng ko'p bonus.
fn render_popup(ui: &MainWindow, st: &AppState) {
    let g = ui.global::<CafeLoyalty>();
    let digits = DIGITS.with(|d| d.borrow().clone());
    g.set_phone_text(format_digits(&digits).into());
    g.set_found(false);
    g.set_can_spend(false);
    g.set_balance_text("".into());
    g.set_cap_text("".into());
    if digits.len() < 9 {
        g.set_popup_error("".into());
        return;
    }
    let f = features(&st.db);
    let Some(settings) = loyalty::LoyaltySettings::from_features(&f) else { return };
    let (balance, spendable) = match st.db.loyalty_balance_spendable(&digits) {
        Ok(b) => b,
        Err(err) => {
            g.set_popup_error(err.to_string().into());
            return;
        }
    };
    g.set_popup_error("".into());
    g.set_found(true);
    g.set_balance_text(format!("{} so'm", format_uzs(balance)).into());
    let subtotal = st.subtotal();
    let base = subtotal - parse_i64_digits(&ui.get_discount_input()).clamp(0, subtotal);
    let cap = loyalty::spend_cap(spendable, base, settings.max_share_pct);
    g.set_can_spend(cap > 0);
    // Bir nechta kassali do'kon, oflayn: shu kassada yozilgan, server hali qabul qilmagan bonus kutadi.
    let waiting = if spendable < balance {
        format!(" ({} so'm bonus server tasdiqlagach ishlatiladi)", format_uzs(balance - spendable.max(0)))
    } else {
        String::new()
    };
    g.set_cap_text(
        if cap > 0 {
            format!("Bu chekda {} so'mgacha bonus bilan to'lash mumkin{waiting}", format_uzs(cap))
        } else if spendable < balance && balance > 0 {
            format!("Bonus hali tasdiqlanmagan{waiting}")
        } else if balance <= 0 {
            format!("Bonus yo'q. Har xariddan {}% bonus yig'iladi", settings.pct)
        } else {
            "Bu chekda bonus bilan to'lab bo'lmaydi".to_string()
        }
        .into(),
    );
}

pub(crate) fn register(ui: &MainWindow, state: &Rc<RefCell<AppState>>) {
    macro_rules! on {
        ($setter:ident, |$ui:ident, $st:ident $(, $arg:ident)*| $body:block) => {{
            let ui_weak = ui.as_weak();
            let st_rc = Rc::clone(state);
            ui.global::<CafeLoyalty>().$setter(move |$($arg),*| {
                let Some($ui) = ui_weak.upgrade() else { return };
                let Ok(mut $st) = st_rc.try_borrow_mut() else { return };
                $st.touch_activity();
                $body
            });
        }};
    }

    on!(on_open, |ui, st| {
        if !module_on(&features(&st.db)) {
            return;
        }
        // Biriktirilgan mijoz (yoki aralash oynada yozilgan telefon) bilan ochiladi.
        let start = match attached(st.active_slot) {
            Some(a) => a.phone,
            None => ui.get_customer_phone().to_string(),
        };
        let digits: String = start.chars().filter(|c| c.is_ascii_digit()).collect();
        let digits = if digits.len() == 12 && digits.starts_with("998") { digits[3..].to_string() } else if digits.len() == 9 { digits } else { String::new() };
        DIGITS.with(|d| *d.borrow_mut() = digits);
        render_popup(&ui, &st);
        ui.global::<CafeLoyalty>().set_popup_open(true);
    });

    on!(on_key, |ui, st, key| {
        DIGITS.with(|d| {
            let next = apply_key(&d.borrow(), key.as_str());
            *d.borrow_mut() = next;
        });
        render_popup(&ui, &st);
    });

    on!(on_attach, |ui, st, use_bonus| {
        let digits = DIGITS.with(|d| d.borrow().clone());
        let phone = match loyalty::normalize_phone(&digits) {
            Ok(p) => p,
            Err(err) => {
                ui.global::<CafeLoyalty>().set_popup_error(err.to_string().into());
                return;
            }
        };
        let slot = st.active_slot;
        SLOTS.with(|s| s.borrow_mut().insert(slot, Attached { phone, use_bonus }));
        ui.global::<CafeLoyalty>().set_popup_open(false);
        refresh_cart_ui(&ui, &st);
    });

    on!(on_detach, |ui, st| {
        let slot = st.active_slot;
        SLOTS.with(|s| s.borrow_mut().remove(&slot));
        ui.global::<CafeLoyalty>().set_popup_open(false);
        refresh_cart_ui(&ui, &st);
    });

    on!(on_close, |ui, st| {
        let _ = &mut st;
        ui.global::<CafeLoyalty>().set_popup_open(false);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keypad_builds_nine_digits_and_formats_them() {
        let mut d = String::new();
        for k in ["9", "0", "1", "2", "3", "4", "5", "6", "7", "8"] {
            d = apply_key(&d, k);
        }
        assert_eq!(d, "901234567", "the 10th digit is ignored");
        assert_eq!(format_digits(&d), "90 123 45 67");
        assert_eq!(apply_key(&d, "back"), "90123456");
        assert_eq!(apply_key(&d, "clear"), "");
        assert_eq!(apply_key("12", "x"), "12");
        assert_eq!(format_digits("901"), "90 1");
    }

    #[test]
    fn closing_a_slot_shifts_the_attached_customers() {
        forget_all();
        let a = |p: &str| Attached { phone: p.into(), use_bonus: false };
        SLOTS.with(|s| {
            let mut m = s.borrow_mut();
            m.insert(0, a("A"));
            m.insert(1, a("B"));
            m.insert(2, a("C"));
        });
        on_slot_closed(1, 3);
        assert_eq!(attached(0).map(|x| x.phone), Some("A".into()));
        assert_eq!(attached(1).map(|x| x.phone), Some("C".into()));
        assert!(attached(2).is_none());
        on_slot_closed(0, 1); // the only receipt is cleared, not removed
        assert!(attached(0).is_none());
        assert_eq!(attached(1).map(|x| x.phone), Some("C".into()));
        forget_all();
    }

    #[test]
    fn a_table_switch_drops_only_that_slots_customer() {
        forget_all();
        let a = |p: &str| Attached { phone: p.into(), use_bonus: true };
        SLOTS.with(|s| {
            let mut m = s.borrow_mut();
            m.insert(0, a("A"));
            m.insert(1, a("B"));
        });
        // table 5 (slot 1) saved and table 7 loaded into the same slot: B's bonus must not follow
        forget_slot(1);
        assert!(attached(1).is_none());
        assert_eq!(attached(0).map(|x| x.phone), Some("A".into()), "other receipts keep theirs, no shifting");
        forget_slot(5); // unknown slot: no-op
        assert_eq!(attached(0).map(|x| x.phone), Some("A".into()));
        forget_all();
    }

    #[test]
    fn short_phone_drops_the_country_code() {
        assert_eq!(short_phone("+998 90 123 45 67"), "90 123 45 67");
    }
}
