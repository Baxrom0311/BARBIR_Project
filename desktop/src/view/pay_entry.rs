//! Keypad payment entry of the kassa screen (naqd / karta / nasiya). Pure functions, unit-tested: the UI only
//! holds the three digit strings and shows what [`summarize`] returns.
use crate::db::sales::PaymentSplit;
use crate::db::format_uzs;

/// Longest amount the keypad accepts (digits): 999 999 999 so'm.
pub const MAX_DIGITS: usize = 9;

/// Applies one keypad key to a digit string. Keys: "0".."9", "00", "back", "clear".
pub fn apply_key(current: &str, key: &str) -> String {
    match key {
        "back" => {
            let mut s = current.to_string();
            s.pop();
            s
        }
        "clear" => String::new(),
        "00" | "0" if current.is_empty() => String::new(), // no leading zeros
        k if k.chars().all(|c| c.is_ascii_digit()) && !k.is_empty() => {
            let mut s = format!("{current}{k}");
            s.truncate(MAX_DIGITS);
            s
        }
        _ => current.to_string(),
    }
}

fn amount(s: &str) -> i64 {
    s.trim().parse::<i64>().unwrap_or(0).max(0)
}

/// What the three typed values mean for a receipt of `total` so'm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaySummary {
    pub cash_owed: i64,
    /// Cash handed over (typed), or exactly what is owed in cash when nothing was typed.
    pub tendered: i64,
    pub card: i64,
    pub debt: i64,
    pub change: i64,
    /// Cash field untouched: its shown value is automatic (exactly the cash owed).
    pub cash_auto: bool,
    pub error: Option<String>,
    /// `None` = a plain cash sale (old path); `Some` = card and/or nasiya takes part.
    pub split: Option<PaymentSplit>,
}

pub fn summarize(total: i64, cash: &str, card: &str, debt: &str) -> PaySummary {
    let (typed_cash, card, debt) = (amount(cash), amount(card), amount(debt));
    let non_cash = card.saturating_add(debt);
    let cash_auto = cash.trim().is_empty();
    let mut error = None;
    let cash_owed = if non_cash > total {
        error = Some(format!("Karta + nasiya ({} so'm) jami summadan oshib ketdi", format_uzs(non_cash)));
        0
    } else {
        total - non_cash
    };
    let tendered = if cash_auto { cash_owed } else { typed_cash };
    if error.is_none() && !cash_auto && tendered < cash_owed {
        error = Some(format!("Naqd yetmaydi: kerak {} so'm", format_uzs(cash_owed)));
    }
    let change = if error.is_none() { (tendered - cash_owed).max(0) } else { 0 };
    let split = if non_cash > 0 {
        Some(PaymentSplit { cash_tendered: if cash_auto { 0 } else { typed_cash }, card, debt })
    } else {
        None
    };
    PaySummary { cash_owed, tendered, card, debt, change, cash_auto, error, split }
}

/// The "Taqsimlangan: 33 500 / 33 500" line of the split dialog (K3) and what follows it on the right.
/// The status is only meaningful while there is no error (the error is shown on its own line).
pub fn alloc_lines(total: i64, s: &PaySummary) -> (String, String) {
    let cash_part = if s.cash_auto { s.cash_owed } else { s.tendered.min(s.cash_owed) };
    let allocated = cash_part.saturating_add(s.card).saturating_add(s.debt);
    let text = format!("Taqsimlangan: {} / {}", format_uzs(allocated), format_uzs(total));
    let status = if s.error.is_some() {
        String::new()
    } else if s.change > 0 {
        format!("Qaytim: {} so'm", format_uzs(s.change))
    } else {
        "Yig'indi to'g'ri".to_string()
    };
    (text, status)
}

/// "Qolgani": the amount that completes the receipt when `active` (0 cash, 1 card, 2 nasiya) is the field
/// being filled. Cash typed counts as what is paid in cash (never more than the total).
pub fn rest_for(active: i32, total: i64, cash: &str, card: &str, debt: &str) -> i64 {
    let others = match active {
        0 => amount(card).saturating_add(amount(debt)),
        1 => amount(cash).saturating_add(amount(debt)),
        _ => amount(cash).saturating_add(amount(card)),
    };
    // Typed cash above the total is change, not part of the settlement.
    let others = if active == 0 { others } else { others.min(total.max(0)) };
    (total - others).max(0)
}

/// What a tap on the Karta (1) or Nasiya (2) row puts into its empty field. Nothing typed: the whole receipt. Cash
/// typed and short of the total: the remainder, so a split needs no "Qolgani" tap. `None` = leave the field alone
/// (cash row, field already typed, nothing left to settle, or only card / nasiya amounts typed so far).
pub fn remainder_on_select(active: i32, total: i64, cash: &str, card: &str, debt: &str) -> Option<i64> {
    if !(1..=2).contains(&active) || total <= 0 {
        return None;
    }
    let target_empty = if active == 1 { amount(card) == 0 } else { amount(debt) == 0 };
    if !target_empty {
        return None;
    }
    let nothing_typed = amount(cash) == 0 && amount(card) == 0 && amount(debt) == 0;
    if !nothing_typed && amount(cash) == 0 {
        return None;
    }
    let rest = rest_for(active, total, cash, card, debt);
    if rest > 0 { Some(rest) } else { None }
}

/// Banknote buttons of the kassa screen (besides "Aniq"): the notes a customer is likely to hand over for `total`,
/// ascending, at most 4. First the real notes above the total (5 000 .. 200 000); when fewer than 4 cover it (a big
/// receipt), round-ups to the next 50 000 / 100 000 / 500 000 / 1 000 000 fill the rest.
pub fn quick_cash_chips(total: i64) -> Vec<i64> {
    const MAX_CHIPS: usize = 4;
    if total <= 0 {
        return Vec::new();
    }
    let mut out: Vec<i64> = [5_000, 10_000, 20_000, 50_000, 100_000, 200_000].into_iter().filter(|n| *n > total).collect();
    out.truncate(MAX_CHIPS);
    if out.len() < MAX_CHIPS {
        for step in [50_000i64, 100_000, 500_000, 1_000_000] {
            let up = total.saturating_add(step - 1) / step * step;
            if up > total && !out.contains(&up) {
                out.push(up);
            }
        }
        out.sort_unstable();
        out.truncate(MAX_CHIPS);
    }
    out
}

/// Text of a banknote button: "50 000", and from a million up "1 mln" / "1,5 mln" so it fits the small button.
pub fn quick_cash_label(v: i64) -> String {
    if v < 1_000_000 {
        return format_uzs(v);
    }
    let hundredths = v / 10_000;
    if hundredths % 100 == 0 {
        format!("{} mln", hundredths / 100)
    } else if hundredths % 10 == 0 {
        format!("{},{} mln", hundredths / 100, hundredths % 100 / 10)
    } else {
        format!("{},{:02} mln", hundredths / 100, hundredths % 100)
    }
}

/// Shown value of a field ("" -> placeholder handled by the UI).
pub fn field_text(s: &str) -> String {
    let n = amount(s);
    if n == 0 { String::new() } else { format_uzs(n) }
}

/// Refund entry: the cashier's three amounts must add up to the refunded total.
pub fn summarize_refund(total: i64, cash: &str, card: &str, debt: &str) -> (crate::db::sales::RefundSplit, Option<String>) {
    let sp = crate::db::sales::RefundSplit { cash: amount(cash), card: amount(card), debt: amount(debt) };
    let sum = sp.cash.saturating_add(sp.card).saturating_add(sp.debt);
    let err = if sum == total {
        None
    } else if sum < total {
        Some(format!("Yana {} so'm qolgan", format_uzs(total - sum)))
    } else {
        Some(format!("{} so'm ortiqcha", format_uzs(sum - total)))
    };
    (sp, err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        assert_eq!(apply_key("", "0"), "");
        assert_eq!(apply_key("", "00"), "");
        assert_eq!(apply_key("2", "00"), "200");
        assert_eq!(apply_key("20", "0"), "200");
        assert_eq!(apply_key("200", "back"), "20");
        assert_eq!(apply_key("", "back"), "");
        assert_eq!(apply_key("123", "clear"), "");
        assert_eq!(apply_key("123456789", "5"), "123456789", "capped");
        assert_eq!(apply_key("12345678", "00"), "123456780".chars().take(9).collect::<String>());
        assert_eq!(apply_key("5", "x"), "5");
    }

    #[test]
    fn plain_cash_stays_on_the_old_path() {
        let s = summarize(230_000, "", "", "");
        assert!(s.split.is_none() && s.cash_auto);
        assert_eq!((s.cash_owed, s.tendered, s.change), (230_000, 230_000, 0));
        let s = summarize(230_000, "250000", "", "");
        assert!(s.split.is_none());
        assert_eq!(s.change, 20_000);
        let s = summarize(230_000, "100000", "", "");
        assert!(s.error.is_some(), "not enough cash");
    }

    #[test]
    fn two_hundred_cash_thirty_card() {
        let s = summarize(230_000, "200000", "30000", "");
        assert_eq!(s.split, Some(PaymentSplit { cash_tendered: 200_000, card: 30_000, debt: 0 }));
        assert_eq!((s.cash_owed, s.change, s.error), (200_000, 0, None));
        // typing only the card amount leaves cash automatic = the rest
        let s = summarize(230_000, "", "30000", "");
        assert_eq!(s.split, Some(PaymentSplit { cash_tendered: 0, card: 30_000, debt: 0 }));
        assert_eq!((s.cash_owed, s.tendered, s.cash_auto), (200_000, 200_000, true));
    }

    #[test]
    fn change_in_a_split() {
        let s = summarize(230_000, "250000", "30000", "");
        assert_eq!((s.cash_owed, s.change), (200_000, 50_000));
    }

    #[test]
    fn nasiya_and_over_limit() {
        let s = summarize(100_000, "40000", "", "60000");
        assert_eq!(s.split, Some(PaymentSplit { cash_tendered: 40_000, card: 0, debt: 60_000 }));
        assert!(s.error.is_none());
        let s = summarize(100_000, "", "70000", "40000");
        assert!(s.error.is_some());
        assert_eq!(s.change, 0);
        // everything on nasiya: nothing owed in cash
        let s = summarize(100_000, "", "", "100000");
        assert_eq!((s.cash_owed, s.error), (0, None));
    }

    #[test]
    fn rest_completes_the_receipt() {
        assert_eq!(rest_for(1, 230_000, "200000", "", ""), 30_000);
        assert_eq!(rest_for(2, 230_000, "100000", "50000", ""), 80_000);
        assert_eq!(rest_for(1, 230_000, "", "", ""), 230_000, "all on card");
        assert_eq!(rest_for(0, 230_000, "", "30000", ""), 200_000, "cash owed");
        assert_eq!(rest_for(1, 100_000, "150000", "", ""), 0, "cash above the total leaves nothing");
    }

    #[test]
    fn alloc_line_for_the_split_dialog() {
        let s = summarize(33_500, "20000", "10000", "3500");
        assert_eq!(alloc_lines(33_500, &s), ("Taqsimlangan: 33 500 / 33 500".to_string(), "Yig'indi to'g'ri".to_string()));
        let s = summarize(33_500, "", "", "");
        assert_eq!(alloc_lines(33_500, &s).0, "Taqsimlangan: 33 500 / 33 500");
        let s = summarize(33_500, "", "10000", "");
        assert_eq!(alloc_lines(33_500, &s).0, "Taqsimlangan: 33 500 / 33 500", "cash is automatic");
        let s = summarize(33_500, "20000", "", "");
        let (text, status) = alloc_lines(33_500, &s);
        assert_eq!(text, "Taqsimlangan: 20 000 / 33 500");
        assert_eq!(status, "", "an error is shown instead");
        let s = summarize(33_500, "50000", "", "");
        assert_eq!(alloc_lines(33_500, &s).1, "Qaytim: 16 500 so'm");
        let s = summarize(33_500, "", "30000", "10000");
        assert_eq!(alloc_lines(33_500, &s), ("Taqsimlangan: 40 000 / 33 500".to_string(), String::new()));
    }

    #[test]
    fn card_or_nasiya_tap_fills_the_remainder_after_cash() {
        // nothing typed: the whole receipt, as before
        assert_eq!(remainder_on_select(1, 230_000, "", "", ""), Some(230_000));
        assert_eq!(remainder_on_select(2, 230_000, "", "", ""), Some(230_000));
        // cash typed: the rest goes to the tapped row
        assert_eq!(remainder_on_select(1, 230_000, "200000", "", ""), Some(30_000));
        assert_eq!(remainder_on_select(2, 100_000, "40000", "", ""), Some(60_000));
        // cash + nasiya typed, tap card: what is left of both
        assert_eq!(remainder_on_select(1, 100_000, "40000", "", "30000"), Some(30_000));
        // the cash row itself, an already typed target, enough / too much cash: leave it alone
        assert_eq!(remainder_on_select(0, 230_000, "", "", ""), None);
        assert_eq!(remainder_on_select(1, 230_000, "100000", "5000", ""), None);
        assert_eq!(remainder_on_select(1, 100_000, "100000", "", ""), None);
        assert_eq!(remainder_on_select(1, 100_000, "150000", "", ""), None);
        // only card typed, tap nasiya: not touched (the cashier decides)
        assert_eq!(remainder_on_select(2, 100_000, "", "30000", ""), None);
        // an empty receipt
        assert_eq!(remainder_on_select(1, 0, "", "", ""), None);
    }

    #[test]
    fn the_filled_remainder_makes_a_valid_split() {
        let rest = remainder_on_select(1, 230_000, "200000", "", "").unwrap();
        let s = summarize(230_000, "200000", &rest.to_string(), "");
        assert_eq!(s.error, None);
        assert_eq!(s.split, Some(PaymentSplit { cash_tendered: 200_000, card: 30_000, debt: 0 }));
    }

    #[test]
    fn quick_cash_chips_follow_the_total() {
        // the real notes above the total, 4 at most
        assert_eq!(quick_cash_chips(14_000), vec![20_000, 50_000, 100_000, 200_000]);
        assert_eq!(quick_cash_chips(8_000), vec![10_000, 20_000, 50_000, 100_000]);
        assert_eq!(quick_cash_chips(34_500), vec![50_000, 100_000, 200_000, 500_000]);
        assert_eq!(quick_cash_chips(500), vec![5_000, 10_000, 20_000, 50_000]);
        // a big receipt: round-ups instead of notes
        assert_eq!(quick_cash_chips(340_000), vec![350_000, 400_000, 500_000, 1_000_000]);
        assert_eq!(quick_cash_chips(120_000), vec![150_000, 200_000, 500_000, 1_000_000]);
        // exactly a note: that note is "Aniq", not a chip
        assert_eq!(quick_cash_chips(50_000), vec![100_000, 200_000, 500_000, 1_000_000]);
        // nothing to pay, nothing to offer
        assert!(quick_cash_chips(0).is_empty());
        assert!(quick_cash_chips(-5).is_empty());
        // every chip is above the total, ascending and unique
        for total in [1, 999, 5_000, 19_999, 60_000, 199_999, 200_001, 987_654] {
            let c = quick_cash_chips(total);
            assert!(!c.is_empty() && c.len() <= 4, "{total}: {c:?}");
            assert!(c.iter().all(|v| *v > total), "{total}: {c:?}");
            assert!(c.windows(2).all(|w| w[0] < w[1]), "{total}: {c:?}");
        }
    }

    #[test]
    fn chip_labels_stay_short() {
        assert_eq!(quick_cash_label(50_000), "50 000");
        assert_eq!(quick_cash_label(200_000), "200 000");
        assert_eq!(quick_cash_label(1_000_000), "1 mln");
        assert_eq!(quick_cash_label(1_500_000), "1,5 mln");
        assert_eq!(quick_cash_label(1_050_000), "1,05 mln");
    }

    #[test]
    fn display() {
        assert_eq!(field_text(""), "");
        assert_eq!(field_text("0"), "");
        assert_eq!(field_text("230000"), "230 000");
    }

    #[test]
    fn refund_must_add_up() {
        let (sp, e) = summarize_refund(230_000, "200000", "30000", "");
        assert!(e.is_none());
        assert_eq!((sp.cash, sp.card, sp.debt), (200_000, 30_000, 0));
        assert_eq!(summarize_refund(230_000, "200000", "", "").1.unwrap(), "Yana 30 000 so'm qolgan");
        assert!(summarize_refund(230_000, "300000", "", "").1.unwrap().contains("ortiqcha"));
    }
}
