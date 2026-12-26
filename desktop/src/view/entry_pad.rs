//! The keypad beside the total on the kassa screen (K1): which keys it accepts and what a typed quantity means.
//! Pure functions, unit-tested.

/// Whether a keypad key may be appended to the quantity / code being typed.
/// The comma is a decimal sign only for kilograms: once, with up to three decimals.
pub fn key_allowed(current: &str, key: &str, kg_entry: bool) -> bool {
    match key {
        "," => kg_entry && !current.is_empty() && !current.contains(','),
        k if !k.is_empty() && k.chars().all(|c| c.is_ascii_digit()) => match current.split_once(',') {
            Some((_, frac)) => frac.len() < 3,
            None => true,
        },
        _ => false,
    }
}

/// Typed MIQDOR of a piece-counted line: a whole number above zero.
pub fn piece_qty(typed: &str) -> Result<i64, &'static str> {
    let t = typed.trim();
    if t.contains(',') || t.contains('.') {
        return Err("Dona butun son bo'lishi kerak");
    }
    let qty: i64 = t.parse().map_err(|_| "Miqdor noto'g'ri")?;
    if qty <= 0 {
        return Err("Miqdor 0 dan katta bo'lishi kerak");
    }
    if qty > 1_000_000 {
        return Err("Miqdor juda katta");
    }
    Ok(qty)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comma_only_for_kilograms() {
        assert!(!key_allowed("2", ",", false), "pieces are whole numbers");
        assert!(key_allowed("2", ",", true));
        assert!(!key_allowed("", ",", true), "no leading comma");
        assert!(!key_allowed("2,5", ",", true), "one comma only");
        assert!(key_allowed("2,5", "5", true));
        assert!(!key_allowed("2,555", "1", true), "at most 3 decimals (grams)");
        assert!(key_allowed("2555", "1", false));
        assert!(!key_allowed("2", "x", false));
    }

    #[test]
    fn piece_quantity_is_a_positive_whole_number() {
        assert_eq!(piece_qty("12"), Ok(12));
        assert_eq!(piece_qty(" 7 "), Ok(7));
        assert!(piece_qty("2.5").is_err());
        assert!(piece_qty("0").is_err());
        assert!(piece_qty("").is_err());
        assert!(piece_qty("99999999999").is_err());
    }
}
