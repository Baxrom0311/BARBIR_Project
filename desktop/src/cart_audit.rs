//! Which goods left a receipt before payment, worked out from the receipt before and after one cart change (pure),
//! and the small glue that stores them in the local audit table (`db::cart_audit`, local only, not synced yet).
use crate::app_state::{AppState, CartLine};
use crate::db::cart_audit::CartRemoval;

struct Tally {
    name: String,
    unit: &'static str,
    qty: i64,
    amount: i64,
}

fn tally(lines: &[CartLine]) -> Vec<(String, Tally)> {
    let mut out: Vec<(String, Tally)> = Vec::new();
    for l in lines {
        let amount = l.line_total();
        match out.iter_mut().find(|(id, _)| *id == l.product.id) {
            Some((_, t)) => {
                t.qty = t.qty.saturating_add(l.base_qty());
                t.amount = t.amount.saturating_add(amount);
            }
            None => out.push((
                l.product.id.clone(),
                Tally { name: l.product.name.clone(), unit: l.unit_code(), qty: l.base_qty(), amount },
            )),
        }
    }
    out
}

/// Products whose quantity went down between `before` and `after` (lines of one product are added up, so moving
/// a product between lines is not a removal). Quantities are base units (dona, or grams for measured goods), the
/// amount is the drop of the receipt value of that product. In the order the products appear in `before`.
pub(crate) fn cart_removals(before: &[CartLine], after: &[CartLine]) -> Vec<CartRemoval> {
    let after = tally(after);
    tally(before)
        .into_iter()
        .filter_map(|(id, b)| {
            let (aq, aa) = after.iter().find(|(aid, _)| *aid == id).map(|(_, a)| (a.qty, a.amount)).unwrap_or((0, 0));
            let qty = b.qty.saturating_sub(aq);
            (qty > 0).then(|| CartRemoval {
                product_id: id,
                product_name: b.name,
                qty_base: qty,
                unit: b.unit.to_string(),
                amount: b.amount.saturating_sub(aa).max(0),
            })
        })
        .collect()
}

/// "2 dona", "1,25 kg".
pub(crate) fn removal_qty_text(qty_base: i64, unit: &str) -> String {
    if crate::weight::is_measured_unit(unit) {
        crate::weight::format_qty_stock(qty_base, unit)
    } else {
        format!("{qty_base} dona")
    }
}

/// Stores what one cart change took off the receipt. Never blocks or fails the cart action: a database error is
/// only logged.
pub(crate) fn record(st: &AppState, before: &[CartLine], after: &[CartLine], action: &str) {
    let removals = cart_removals(before, after);
    if removals.is_empty() {
        return;
    }
    let (staff_id, name) = st.current_staff.as_ref().map(|s| (s.id.clone(), s.full_name.clone())).unwrap_or_default();
    let shift_id = st.current_shift().map(|s| s.id).unwrap_or_default();
    if let Err(err) = st.db.record_cart_removals(&shift_id, &staff_id, &name, action, &removals) {
        tracing::warn!("savatdan o'chirilgan qatorlar yozilmadi: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::products::Product;

    fn product(id: &str, price: i64, pack_qty: i64) -> Product {
        Product {
            id: id.into(),
            name: format!("Tovar {id}"),
            barcode: format!("bc-{id}"),
            pack_barcode: None,
            category: String::new(),
            pack_qty,
            stock_qty: 100,
            min_stock_qty: 0,
            cost_price: price / 2,
            sale_price: price,
            pack_sale_price: None,
            is_marked: false,
            is_active: true,
            created_at: String::new(),
            updated_at: String::new(),
            sku: String::new(),
            is_weighed: false,
            unit: "dona".into(),
            min_qty: 0,
            max_qty: 0,
        }
    }

    fn line(p: &Product, qty: i64, pack: bool) -> CartLine {
        CartLine { list_price: Default::default(), product: p.clone(), sold_as_pack: pack, qty, marking_code: None, note: String::new(), combo: None, variant_id: None }
    }

    #[test]
    fn removing_a_line_records_its_quantity_and_value() {
        let (a, b) = (product("a", 5_000, 1), product("b", 2_000, 1));
        let before = vec![line(&a, 2, false), line(&b, 1, false)];
        let after = vec![line(&b, 1, false)];
        let r = cart_removals(&before, &after);
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].product_id.as_str(), r[0].qty_base, r[0].amount), ("a", 2, 10_000));
        assert_eq!(r[0].unit, "dona");
    }

    #[test]
    fn lowering_a_quantity_records_only_the_difference() {
        let a = product("a", 5_000, 1);
        let r = cart_removals(&[line(&a, 3, false)], &[line(&a, 2, false)]);
        assert_eq!((r[0].qty_base, r[0].amount), (1, 5_000));
    }

    #[test]
    fn clearing_the_basket_records_every_product_in_order() {
        let (a, b) = (product("a", 1_000, 1), product("b", 2_000, 1));
        let r = cart_removals(&[line(&b, 1, false), line(&a, 4, false)], &[]);
        let ids: Vec<&str> = r.iter().map(|x| x.product_id.as_str()).collect();
        assert_eq!(ids, ["b", "a"]);
        assert_eq!(r[1].qty_base, 4);
    }

    #[test]
    fn packs_count_in_base_units_and_lines_of_one_product_add_up() {
        let a = product("a", 1_000, 6);
        // one block (6 dona) + 2 dona, then the block line is removed: 6 dona left the receipt
        let before = vec![line(&a, 1, true), line(&a, 2, false)];
        let after = vec![line(&a, 2, false)];
        let r = cart_removals(&before, &after);
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].qty_base, 6);
    }

    #[test]
    fn nothing_removed_means_no_rows() {
        let a = product("a", 1_000, 1);
        assert!(cart_removals(&[line(&a, 2, false)], &[line(&a, 2, false)]).is_empty());
        assert!(cart_removals(&[line(&a, 2, false)], &[line(&a, 3, false)]).is_empty());
        assert!(cart_removals(&[], &[]).is_empty());
    }

    #[test]
    fn quantity_texts() {
        assert_eq!(removal_qty_text(3, "dona"), "3 dona");
        assert!(removal_qty_text(1_250, "kg").ends_with("kg"));
    }
}
