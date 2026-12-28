//! Extracted from main.rs (pure move, no behaviour change).
#![allow(unused_imports)]
use crate::*;

#[derive(Clone, Debug)]
pub(crate) struct CartLine {
    pub(crate) product: Product,
    pub(crate) sold_as_pack: bool,
    pub(crate) qty: i64,
    pub(crate) marking_code: Option<String>,
    /// Kafe: shu QATORning taom izohi ("piyozsiz"). Qator bilan birga yuradi (o'chirilsa / surilsa ham), shuning
    /// uchun bir taomning ikki qatori turli izoh olishi mumkin. Do'konda doim bo'sh (izoh oynasi faqat kafe UI da).
    pub(crate) note: String,
    /// Kafe kombo: shu qatorning tarkibi (tanlangan almashtirishlar bilan). `None` = oddiy qator (do'konda doim),
    /// yoki tarkibi tanlanmagan kombo (skaner / stol / telefon) — u standart tarkib bilan sotiladi.
    pub(crate) combo: Option<crate::cafe::combos::ComboPick>,
    /// O'lcham / rang varianti: `product` is then the variant view of the product (its label, price, stock and
    /// barcode, see `db::variants::overlay`) while `product.id` stays the product's id. `None` everywhere else.
    pub(crate) variant_id: Option<String>,
    /// Ulgurji narx (`wholesale` moduli): chekning narx ro'yxati / miqdor narxi bo'yicha shu qatorning narxi (qadoq
    /// qatorida qadoq narxi, o'lchanadiganida 1 birlik narxi) — checkout hisoblaydigan narx bilan bir xil
    /// (`crate::wholesale::line_unit_price`). `None` = oddiy chakana narx (oziq-ovqat do'konida doim). Cell:
    /// `refresh_cart_ui` (o'qish uchun berilgan holat) faol chekni har yangilanishda qayta narxlaydi.
    pub(crate) list_price: std::cell::Cell<Option<i64>>,
}

impl CartLine {
    /// Oddiy qator: izohsiz, DataMatrix kodisiz va kombo tarkibisiz (kafe "oddiy qo'shish" faqat shunday qatorga qo'shiladi).
    pub(crate) fn is_plain(&self) -> bool {
        self.marking_code.is_none() && self.note.is_empty() && self.combo.is_none()
    }

    /// Savat qatoridagi nom: kombo bo'lsa tarkibi bilan ("Kombo 1 (Burger, Fri, Fanta (+3 000))").
    pub(crate) fn display_name(&self) -> String {
        let name = match &self.combo {
            Some(c) if !c.items.is_empty() => format!("{} ({})", self.product.name, c.summary()),
            _ => self.product.name.clone(),
        };
        match self.seasonal_discount() {
            Some((pct, _)) => format!("{name} (-{pct}%)"),
            None => name,
        }
    }

    /// What the stock of this line is counted against: the variant, else the product.
    pub(crate) fn stock_key(&self) -> String {
        match &self.variant_id {
            Some(v) => format!("variant:{v}"),
            None => self.product.id.clone(),
        }
    }

    /// Mavsumiy chegirma of this line (`(percent, rule name)`): the same rule checkout applies.
    pub(crate) fn seasonal_discount(&self) -> Option<(i64, String)> {
        crate::db::discounts::cached_rule_for(&self.product.id, &self.product.category)
    }

    /// Weighed line: `qty` is GRAMS and the price is so'm per kg (see `crate::weight`).
    pub(crate) fn is_weighed(&self) -> bool {
        self.product.is_weighed
    }

    /// `dona`, `kg`, `litr` or `metr`.
    pub(crate) fn unit_code(&self) -> &'static str {
        self.product.unit_code()
    }

    pub(crate) fn unit_price(&self) -> i64 {
        if let Some(p) = self.list_price.get() {
            return p;
        }
        if self.is_weighed() {
            self.product.sale_price
        } else if self.sold_as_pack && self.product.pack_qty > 1 {
            self.product.effective_pack_sale_price()
        } else if let Some(c) = &self.combo {
            crate::cafe::combos::combo_unit_price(self.product.sale_price, c)
        } else {
            self.product.sale_price
        }
    }

    /// The line after the seasonal discount (what checkout charges for it).
    pub(crate) fn line_total(&self) -> i64 {
        let gross = self.gross_total();
        match self.seasonal_discount() {
            Some((pct, _)) => gross - crate::db::discounts::line_discount(gross, pct),
            None => gross,
        }
    }

    /// The line before the seasonal discount.
    pub(crate) fn gross_total(&self) -> i64 {
        // The weight dialog bounds the weight, so a weighed amount always fits; 0 only guards a corrupt value.
        crate::weight::line_amount(self.is_weighed(), self.unit_price(), self.qty)
            .unwrap_or(0)
            .max(0)
    }

    pub(crate) fn base_qty(&self) -> i64 {
        if self.is_weighed() {
            self.qty
        } else if self.sold_as_pack && self.product.pack_qty > 1 {
            self.qty.saturating_mul(self.product.pack_qty)
        } else {
            self.qty
        }
    }
}

#[derive(Clone)]
pub(crate) struct HardwareState {
    pub(crate) printer_online: Arc<AtomicBool>,
    pub(crate) scanner_online: Arc<AtomicBool>,
}

impl HardwareState {
    pub(crate) fn new() -> Self {
        Self {
            printer_online: Arc::new(AtomicBool::new(false)),
            scanner_online: Arc::new(AtomicBool::new(true)),
        }
    }
}

pub(crate) struct AppState {
    pub(crate) db: Database,
    /// Who is signed in right now (identified by their PIN). `None` on the login screen.
    pub(crate) current_staff: Option<crate::db::staff::Staff>,
    /// Who is using Ombor right now (the owner / clerk who signed in, or one who entered Ombor from a cashier's kassa).
    pub(crate) ombor_actor: Option<crate::db::staff::Staff>,
    pub(crate) sync_state: SyncState,
    pub(crate) hw_state: HardwareState,
    pub(crate) updater_state: UpdaterState,
    /// Receipts of the signed-in cashier: the active one plus those put on hold (at most [`MAX_HELD_CARTS`]).
    pub(crate) carts: Vec<Vec<CartLine>>,
    pub(crate) active_slot: usize,
    pub(crate) last_scanned_idx: Option<usize>,
    pub(crate) pin_buffer: String,
    pub(crate) auth_pin_buffer: String,
    pub(crate) auth_pin_first: String,
    pub(crate) ombor_filter: ProductFilter,
    pub(crate) last_activity: Instant,
    pub(crate) toast_expires_at: Option<Instant>,
    pub(crate) data_dir: PathBuf,
    pub(crate) last_printed_sale: Option<SaleRecord>,
    pub(crate) last_printed_shift: Option<(crate::db::sales::Shift, bool)>,
    /// When the last sale was completed: a double tap / held F12 right after it must not sell the next held receipt.
    pub(crate) last_checkout_at: Option<Instant>,
    /// Signature of the cart that was on screen when the "QAYTIM BERING" card was shown; any change clears the card.
    pub(crate) done_card_sig: std::cell::Cell<Option<u64>>,
    /// Set by the label-printing thread when the tags went out, so the timer can clear the selection.
    pub(crate) tags_printed: Arc<AtomicBool>,
    pub(crate) receipt_timer: Rc<Timer>,
    pub(crate) last_auto_intake_total: i64,
    /// O4 Kirim: the partiya being typed (written to the database only by "KIRIMNI SAQLASH").
    pub(crate) kirim_batch: Vec<crate::callbacks::kirim::BatchLine>,
    pub(crate) calc: calculator::CalcEngine,
    pub(crate) calendar_target: i32,
    pub(crate) calendar_year: i32,
    pub(crate) calendar_month: u32,
    /// Refund waiting for the owner PIN (set when a cashier presses "Vozvrat").
    pub(crate) license: crate::license::manager::LicenseHandle,
    /// Last shop-profile version shown in the settings screen.
    pub(crate) profile_seen: u64,
    pub(crate) pending_refund: Option<String>,
    /// The owner PIN was asked for a sale that takes some line's stock below zero.
    pub(crate) pending_oversell: bool,
    /// The owner approved the sale that is being re-submitted (used by exactly one checkout).
    pub(crate) oversell_approved: bool,
    /// Name of the owner who approved that sale (recorded with it).
    pub(crate) oversell_approver: Option<String>,
    /// The owner PIN was asked for a cash operation above the limit.
    pub(crate) pending_cashop_owner: bool,
    /// Name of the owner who approved the cash operation being re-submitted (used by exactly one confirm).
    pub(crate) cashop_approver: Option<String>,
    /// The owner PIN was asked for a Z close while cash-on-delivery orders of the shift are still out.
    pub(crate) pending_z_owner: bool,
    /// Name of the owner who approved that Z close (used by exactly one confirm).
    pub(crate) z_cod_approver: Option<String>,
    /// Digits typed on the shift dialog's keypad (opening / closing cash).
    pub(crate) shift_cash_digits: String,
    /// The quick-products section that is open (Ombor editor and the sales screen share it).
    pub(crate) quick_selected: String,
    pub(crate) assistant_history: Vec<(String, String)>,
    /// NARX entry mode: the catalog list is narrowed to products at exactly this sale price.
    pub(crate) price_filter: Option<i64>,
    /// Ombor chip "Sotilmayapti": products in stock that sold nothing in 30 days.
    pub(crate) dead_only: bool,
    /// Ombor chip "Muddati": products whose latest dated batch expires soon.
    pub(crate) expiry_only: bool,
    /// When each waiting receipt was put aside (slot -> instant), for the "4 daq" label.
    pub(crate) held_at: std::collections::HashMap<usize, Instant>,
    pub(crate) assistant_actions: Vec<crate::assistant::Action>,
    /// "Chek kerak emas": the next sale is not printed (resets itself after that sale).
    pub(crate) no_receipt: bool,
    /// Teglar screen: product id -> number of tags to print.
    pub(crate) tag_selection: std::collections::HashMap<String, i64>,
    /// Characters typed while no text field had focus (a barcode scanner), with the time of the first and last one.
    pub(crate) scan_buf: String,
    pub(crate) scan_times: Option<(Instant, Instant)>,
    /// Cash operation dialog: typed amount, the receiving cashier's PIN, and the pending hand-over.
    pub(crate) cashop_digits: String,
    pub(crate) cashop_pin: String,
    pub(crate) cashop_receivers: Vec<(String, String, String)>, // (staff id, shift id, name)
    pub(crate) cashop_pending: Option<(i64, usize)>,
    /// The receipt whose refund split is being entered: (sale id, refunded total, receipt label, had nasiya part).
    pub(crate) refund_draft: Option<(String, i64, String, bool)>,
    /// A verified owner PIN authorizes refunds until this instant.
    pub(crate) refund_authorized_until: Option<Instant>,
    /// Name of the owner who approved the refund being made (owner PIN or an owner's Ombor session).
    pub(crate) refund_approver: Option<String>,
    /// What the open weight dialog will change on confirm.
    pub(crate) weight_target: Option<WeightTarget>,
    /// Keeps scanner keystrokes out of the weight dialog.
    pub(crate) weight_guard: crate::weight::KeyGuard,
}

/// Target of the weight-entry dialog (weighed goods).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum WeightTarget {
    /// A product picked from search/catalog/SKU: confirm appends a new cart line.
    NewLine { product_id: String },
    /// Tap on an existing cart line: confirm replaces its weight.
    EditLine { index: usize },
}

pub(crate) const MAX_HELD_CARTS: usize = 9;

/// A checkout request that arrives this soon after a completed sale is ignored (double tap, F12 auto-repeat).
pub(crate) const CHECKOUT_COOLDOWN_MS: u128 = 1200;

/// `true` while a new checkout must be ignored because a sale was completed just now.
pub(crate) fn checkout_cooling_down(last: Option<Instant>, now: Instant) -> bool {
    last.is_some_and(|t| now.saturating_duration_since(t).as_millis() < CHECKOUT_COOLDOWN_MS)
}

/// Cheap fingerprint of the receipt on screen (slot + lines): the change card disappears when it changes.
pub(crate) fn cart_signature<'a>(slot: usize, lines: impl Iterator<Item = (&'a str, bool, i64)>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    slot.hash(&mut h);
    for (id, pack, qty) in lines {
        id.hash(&mut h);
        pack.hash(&mut h);
        qty.hash(&mut h);
    }
    h.finish()
}

impl AppState {
    /// Puts the active receipt on hold and starts a new one. `false` when the limit is reached.
    pub(crate) fn new_cart(&mut self) -> bool {
        if self.carts.len() >= MAX_HELD_CARTS {
            return false;
        }
        self.held_at.insert(self.active_slot, Instant::now());
        self.carts.push(Vec::new());
        self.active_slot = self.carts.len() - 1;
        self.held_at.remove(&self.active_slot);
        self.last_scanned_idx = None;
        true
    }

    /// After a sale: the paid receipt disappears; the next held one (if any) becomes active.
    pub(crate) fn finish_active_cart(&mut self) {
        if self.carts.len() > 1 {
            self.carts.remove(self.active_slot);
            self.held_at.clear();
            self.active_slot = self.active_slot.min(self.carts.len() - 1);
        } else {
            self.carts[0].clear();
            self.active_slot = 0;
        }
        self.last_scanned_idx = None;
    }

    /// Fresh, empty receipts (a new session).
    pub(crate) fn reset_carts(&mut self) {
        // Kafe: xotiradagi taom izohlari ham yangidan (do'konda bo'sh — inert).
        crate::callbacks::cafe::forget_all_notes();
        self.carts = vec![Vec::new()];
        self.held_at.clear();
        self.active_slot = 0;
        self.last_scanned_idx = None;
    }

    pub(crate) fn active_cart(&self) -> &Vec<CartLine> {
        &self.carts[self.active_slot]
    }

    pub(crate) fn active_cart_mut(&mut self) -> &mut Vec<CartLine> {
        &mut self.carts[self.active_slot]
    }

    pub(crate) fn subtotal(&self) -> i64 {
        self.active_cart().iter().map(CartLine::line_total).fold(0i64, i64::saturating_add)
    }

    /// The signed-in cashier's open shift (every sale, refund and cash operation lands here).
    pub(crate) fn current_shift(&self) -> Option<crate::db::sales::Shift> {
        let staff = self.current_staff.as_ref()?;
        self.db.open_shift_of(&staff.id).ok().flatten()
    }

    /// The shop owner, when the person in Ombor is the owner.
    pub(crate) fn ombor_owner(&self) -> Option<crate::db::staff::Staff> {
        self.ombor_actor.clone().filter(|s| s.role == crate::db::staff::ROLE_OWNER)
    }

    /// Name written on receipts and shifts.
    pub(crate) fn actor_name(&self) -> String {
        self.current_staff.as_ref().map(|s| s.full_name.clone()).unwrap_or_default()
    }

    /// Fingerprint of the active receipt (see [`cart_signature`]).
    pub(crate) fn active_cart_signature(&self) -> u64 {
        cart_signature(
            self.active_slot,
            self.active_cart().iter().map(|l| (l.product.id.as_str(), l.sold_as_pack, l.qty)),
        )
    }

    pub(crate) fn touch_activity(&mut self) {
        self.last_activity = Instant::now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn a_checkout_right_after_a_sale_is_ignored() {
        let t = Instant::now();
        assert!(!checkout_cooling_down(None, t));
        assert!(checkout_cooling_down(Some(t), t));
        assert!(checkout_cooling_down(Some(t), t + Duration::from_millis(300)));
        assert!(!checkout_cooling_down(Some(t), t + Duration::from_millis(2000)));
        // a clock that looks "earlier" than the sale must not panic
        assert!(checkout_cooling_down(Some(t + Duration::from_millis(5)), t));
    }

    #[test]
    fn cart_signature_changes_with_slot_lines_and_quantity() {
        let a = cart_signature(0, [("p1", false, 2)].into_iter());
        assert_eq!(a, cart_signature(0, [("p1", false, 2)].into_iter()));
        assert_ne!(a, cart_signature(1, [("p1", false, 2)].into_iter()));
        assert_ne!(a, cart_signature(0, [("p1", false, 3)].into_iter()));
        assert_ne!(a, cart_signature(0, [("p1", true, 2)].into_iter()));
        assert_ne!(a, cart_signature(0, [("p1", false, 2), ("p2", false, 1)].into_iter()));
        assert_ne!(a, cart_signature(0, std::iter::empty()));
    }
}
