//! Extracted from main.rs (pure move, no behaviour change).
#![allow(unused_imports)]
use crate::*;

pub(crate) fn sync_carts_with_live_db(state: &mut AppState) -> bool {
    let mut adjusted = false;
    for cart in &mut state.carts {
        let mut used_per_product: std::collections::HashMap<String, i64> =
            std::collections::HashMap::new();
        let mut next_cart: Vec<CartLine> = Vec::with_capacity(cart.len());
        for mut line in cart.drain(..) {
            let Ok(live_prod) = state.db.get_line_product(&line.product.id, line.variant_id.as_deref()) else {
                adjusted = true;
                continue;
            };
            if !live_prod.is_active {
                adjusted = true;
                continue;
            }
            if live_prod.unit_code() != line.product.unit_code() {
                // The product switched its unit (dona / kg / litr / metr) while it sat in the cart: the old quantity
                // would be read in the wrong unit, so the line is dropped (the cashier re-adds it).
                adjusted = true;
                continue;
            }
            line.product = live_prod;
            if line.product.is_weighed {
                line.sold_as_pack = false;
            }
            let pq = line.product.pack_qty.max(1);
            if line.sold_as_pack && pq <= 1 {
                line.sold_as_pack = false;
            }
            // Kafe kombo: tarkib / qo'shimcha narx / modul holati checkout hisoblaydigan narxga keltiriladi.
            if refresh_combo_line(&state.db, &mut line) {
                adjusted = true;
            }
            let used = *used_per_product.get(&line.stock_key()).unwrap_or(&0);
            // Kafe: qoldiqsiz taom (track_stock = 0) qoldiqqa qisqartirilmaydi. Do'konda doim false.
            let avail = if crate::callbacks::cafe::stockless(&state.db, &line.product.id) {
                i64::MAX
            } else {
                (line.product.stock_qty - used).max(0)
            };
            // Piece goods may go over the stock (the owner's PIN is asked at checkout); measured goods stay capped.
            if line.product.is_weighed && line.base_qty() > avail {
                adjusted = true;
                if avail <= 0 {
                    continue;
                }
                if line.sold_as_pack {
                    let max_packs = avail / pq;
                    if max_packs > 0 {
                        line.qty = max_packs;
                    } else {
                        line.sold_as_pack = false;
                        line.qty = avail;
                    }
                } else {
                    line.qty = avail;
                }
            }
            *used_per_product.entry(line.stock_key()).or_insert(0) += line.base_qty();
            next_cart.push(line);
        }
        *cart = next_cart;
    }
    adjusted
}

/// Kafe kombo: the combo this line is sold as NOW (`Database::cafe_combo_live_pick`, the checkout rule) when it differs
/// from the pick saved in the cart: `Some(new)` (`Some(None)` = checkout sells it as a plain product now: module off,
/// no longer a combo). `None` = unchanged, not a picked combo line, or a read error (logged; checkout decides).
/// Lines without picks (scanner / table / phone) are sold with the live defaults (surcharge 0) and never differ.
/// Shops: `combo` is always `None`, so no query.
pub(crate) fn live_combo_change(db: &Database, line: &CartLine, as_pack: bool) -> Option<Option<crate::cafe::combos::ComboPick>> {
    let old = line.combo.as_ref()?;
    match db.cafe_combo_live_pick(&line.product.id, &old.slot_picks(), as_pack) {
        Ok(live) if live.as_ref() != Some(old) => Some(live),
        Ok(_) => None,
        Err(err) => {
            tracing::warn!(error = %err, product = %line.product.id, "kombo: joriy tarkibni o'qib bo'lmadi");
            None
        }
    }
}

/// Brings a combo cart line to what checkout will charge (live surcharges, deactivated swap -> default, module off ->
/// plain line), so the screen total always equals the sale. `true` = the line changed.
pub(crate) fn refresh_combo_line(db: &Database, line: &mut CartLine) -> bool {
    match live_combo_change(db, line, line.sold_as_pack) {
        Some(live) => {
            line.combo = live;
            true
        }
        None => false,
    }
}

/// Read-only: how many lines of this receipt no longer match the live catalog (product gone / switched unit, stock
/// lower than the quantity, sale price or pack size changed by another kassa or the phone). Nothing is changed.
/// [`sync_carts_with_live_db`] makes exactly these lines match again.
pub(crate) fn cart_drift(db: &Database, cart: &[CartLine]) -> usize {
    let mut used: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    let mut drifted = 0usize;
    for line in cart {
        let Ok(live) = db.get_line_product(&line.product.id, line.variant_id.as_deref()) else {
            drifted += 1;
            continue;
        };
        if !live.is_active || live.unit_code() != line.product.unit_code() {
            drifted += 1;
            continue;
        }
        let pq = live.pack_qty.max(1);
        let as_pack = line.sold_as_pack && !live.is_weighed && pq > 1;
        let base = if live.is_weighed {
            line.qty
        } else if as_pack {
            line.qty.saturating_mul(pq)
        } else {
            line.qty
        };
        let already = *used.get(&line.stock_key()).unwrap_or(&0);
        // Kafe: qoldiqsiz taom (track_stock = 0) qoldiq bo'yicha hech qachon "o'zgargan" hisoblanmaydi (do'konda doim false),
        // aks holda checkout har bosishda savatni "yangilab" sotuvni to'xtatib qo'yardi.
        let avail = if crate::callbacks::cafe::stockless(db, &live.id) {
            i64::MAX
        } else {
            (live.stock_qty - already).max(0)
        };
        let price_changed = live.sale_price != line.product.sale_price
            || live.effective_pack_sale_price() != line.product.effective_pack_sale_price()
            // Kafe kombo: surcharge / components / module state differ from what checkout will use.
            || live_combo_change(db, line, as_pack).is_some();
        // Piece goods over the stock are not drift: checkout asks the owner's PIN for them (see `cart_oversold`).
        if as_pack != line.sold_as_pack || (live.is_weighed && base > avail) || price_changed {
            drifted += 1;
        }
        *used.entry(line.stock_key()).or_insert(0) += base;
    }
    drifted
}

/// Pure: names of the products whose total quantity on one receipt exceeds their stock.
/// Each line is `(product id, name, live stock, base units on this line)`; lines of one product are added up.
pub(crate) fn oversold_names(lines: &[(String, String, i64, i64)]) -> Vec<String> {
    let mut totals: Vec<(String, String, i64, i64)> = Vec::new();
    for (id, name, stock, qty) in lines {
        match totals.iter_mut().find(|t| t.0 == *id) {
            Some(t) => t.3 = t.3.saturating_add(*qty),
            None => totals.push((id.clone(), name.clone(), *stock, *qty)),
        }
    }
    totals.into_iter().filter(|t| t.3 > t.2).map(|t| t.1).collect()
}

/// Pure: a sale that takes any stock below zero needs the owner's PIN, unless the owner is the one selling.
pub(crate) fn oversell_needs_owner_pin(oversold: &[String], seller_is_owner: bool) -> bool {
    !oversold.is_empty() && !seller_is_owner
}

/// Names of the products this receipt would take below zero stock (live stock from the database).
/// Kafe kombo: the stock-tracked components of combo lines count too (resolved like checkout resolves them, lines
/// without picks with the defaults), added up with plain lines of the same product — so a short component asks the
/// owner's PIN instead of failing the sale.
pub(crate) fn cart_oversold(db: &Database, cart: &[CartLine]) -> Vec<String> {
    // One settings read; shops / module off: no combo queries at all.
    let combos_on = db.cafe_combos_active();
    let mut lines: Vec<(String, String, i64, i64)> = Vec::with_capacity(cart.len());
    for l in cart {
        // Kafe: qoldiqsiz taom hech qachon "qoldiqdan oshgan" emas (do'konda filtr hech narsani olib tashlamaydi).
        if !crate::callbacks::cafe::stockless(db, &l.product.id) {
            let stock = db
                .get_line_product(&l.product.id, l.variant_id.as_deref())
                .map(|p| p.stock_qty)
                .unwrap_or(l.product.stock_qty);
            lines.push((l.stock_key(), l.product.name.clone(), stock, l.base_qty()));
        }
        if combos_on {
            lines.extend(combo_component_demand(db, l));
        }
    }
    oversold_names(&lines)
}

/// `(component id, name, live stock, pieces)` of the stock-tracked components of a combo line (empty otherwise).
fn combo_component_demand(db: &Database, l: &CartLine) -> Vec<(String, String, i64, i64)> {
    let picks = l.combo.as_ref().map(crate::cafe::combos::ComboPick::slot_picks).unwrap_or_default();
    let pick = match db.cafe_combo_live_pick(&l.product.id, &picks, l.sold_as_pack) {
        Ok(Some(p)) => p,
        Ok(None) => return Vec::new(),
        Err(err) => {
            tracing::warn!(error = %err, product = %l.product.id, "kombo: tarkib qoldig'ini o'qib bo'lmadi");
            return Vec::new();
        }
    };
    pick.items
        .iter()
        .filter(|i| !crate::callbacks::cafe::stockless(db, &i.product_id))
        .filter_map(|i| {
            let p = db.get_product_by_id(&i.product_id).ok()?;
            Some((p.id, p.name, p.stock_qty, i.qty.max(1).saturating_mul(l.base_qty())))
        })
        .collect()
}

pub(crate) fn cart_base_qty_for_product(cart: &[CartLine], product_id: &str) -> i64 {
    cart.iter()
        .filter(|l| l.product.id == product_id && l.variant_id.is_none())
        .map(CartLine::base_qty)
        .sum()
}

pub(crate) fn add_scanned_code_to_cart(ui: &MainWindow, state: &mut AppState, raw_code: &str) {
    // The QR printed on a sale receipt (`BBCHK...`) opens that receipt for a refund instead of adding a product.
    if let Some(sale_id) = crate::hardware::receipt_code::parse_receipt_scan(raw_code) {
        open_refund_from_scan(ui, state, &sale_id);
        return;
    }
    // While the refund dialog is open a product scan must not land in the cart behind it.
    if ui.get_refund_modal_open() {
        set_toast(ui, state, "Vozvrat oynasi ochiq: tovar qo'shish uchun avval uni yoping", true);
        return;
    }
    let parsed = parse_scanner_input(raw_code);
    if parsed.barcode.is_empty() {
        return;
    }
    // Independent license checkpoint (full verification, not the cached flag). Unit tests have no license key.
    if !cfg!(test) && !license::current_state(&state.db).allows_sales() {
        ui.set_license_modal_open(true);
        set_toast(ui, state, "Litsenziya kerak — savdo vaqtincha bloklangan", true);
        return;
    }

    // Scale labels are only recognised when the owner turned them on; a real barcode always wins over them.
    let scale_label = if state.db.scale_barcodes_enabled() {
        crate::weight::parse_scale_label(&parsed.barcode)
    } else {
        None
    };

    // O'lcham / rang varianti: its own barcode sells that variant (module `variants`).
    if ui.global::<Modules>().get_variants() {
        match state.db.variant_by_barcode(&parsed.barcode) {
            Ok(Some((product, variant))) => {
                add_variant_to_cart(ui, state, &product, &variant);
                return;
            }
            Ok(None) => {}
            Err(err) => tracing::warn!(error = %err, "variant shtrix-kodini qidirib bo'lmadi"),
        }
    }

    // Real barcode first; only then an exact SKU (short code typed for weighed / loose goods).
    let found = match state.db.resolve_scanned_code(&parsed.barcode) {
        Ok(Some(m)) => Some(m),
        // A short pure-number code that is neither a barcode nor a SKU must not silently pick a product by
        // prefix (typing 12 must never add SKU 120).
        Ok(None) if parsed.barcode.len() <= 6 && parsed.barcode.chars().all(|c| c.is_ascii_digit()) => None,
        Ok(None) if scale_label.is_some() => None,
        Ok(None) => {
            // Fallback: try first FTS5 search hit if cashier typed product name
            state
                .db
                .search_products(&parsed.barcode, ProductFilter::All, None, 1)
                .ok()
                .and_then(|mut v| v.pop())
                .map(|product| crate::db::products::ScanMatch {
                    product,
                    matched_pack_barcode: false,
                })
        }
        Err(err) => {
            set_toast(ui, state, &format!("Qidirish xatosi: {err}"), true);
            return;
        }
    };

    // Optional scale label (EAN-13 `2 PPPPP WWWWW C`); only when the owner enabled it and no real barcode matched.
    if found.is_none() {
        if let Some(label) = scale_label {
            add_scale_label_to_cart(ui, state, label);
            return;
        }
    }

    let Some(scan_match) = found else {
        set_toast(ui, state, &format!("Tovar topilmadi: {}", parsed.barcode), true);
        return;
    };
    add_matched_product_to_cart(ui, state, scan_match, parsed.marking_code);
}

/// Adds one piece of a variant (scanned by its own barcode) to the active cart: merges into the line of the same
/// variant, warns when its stock is short (checkout then asks the owner's PIN, like products).
pub(crate) fn add_variant_to_cart(
    ui: &MainWindow,
    state: &mut AppState,
    product: &Product,
    variant: &crate::db::variants::ProductVariant,
) {
    let view = crate::db::variants::overlay(product, variant);
    let in_cart: i64 =
        state.active_cart().iter().filter(|l| l.variant_id.as_deref() == Some(variant.id.as_str())).map(CartLine::base_qty).sum();
    if in_cart.saturating_add(1) > view.stock_qty {
        set_toast(ui, state, "Qoldiq yetarli emas: egasi PIN kerak", true);
    }
    ui.set_last_scanned_name(view.name.clone().into());
    ui.set_last_scanned_price(format!("{} so'm", format_uzs(view.sale_price)).into());
    let cart = state.active_cart_mut();
    if let Some(pos) = variant_merge_target(cart.as_slice(), &variant.id) {
        cart[pos].product.stock_qty = view.stock_qty;
        cart[pos].qty += 1;
        state.last_scanned_idx = Some(pos);
    } else {
        cart.push(CartLine {
            product: view,
            sold_as_pack: false,
            qty: 1,
            marking_code: None,
            note: String::new(),
            combo: None,
            variant_id: Some(variant.id.clone()),
            list_price: Default::default(),
        });
        state.last_scanned_idx = Some(cart.len().saturating_sub(1));
    }
    refresh_cart_ui(ui, state);
}

/// The cart line a scanned variant joins (`None` = a new line).
pub(crate) fn variant_merge_target(cart: &[CartLine], variant_id: &str) -> Option<usize> {
    cart.iter().position(|l| l.variant_id.as_deref() == Some(variant_id) && l.marking_code.is_none() && l.note.is_empty())
}

/// Adds a found product to the active cart (scanner / search / kafe menu tile): weight dialog, stock checks, merge.
pub(crate) fn add_matched_product_to_cart(
    ui: &MainWindow,
    state: &mut AppState,
    scan_match: crate::db::products::ScanMatch,
    marking_code: Option<String>,
) {
    // Kafe stop-list: "TUGADI" taom skaner / katalogdan ham qo'shilmaydi. Do'konda / modul o'chiq: so'rovsiz None.
    if let Some(msg) = crate::callbacks::cafe_stop::blocked(&state.db, &scan_match.product.id, &scan_match.product.name) {
        set_toast(ui, state, &msg, true);
        return;
    }
    // Kafe: qoldiqsiz taom (track_stock = 0) qoldiq tekshiruvisiz qo'shiladi. Do'konda doim false.
    let stockless = crate::callbacks::cafe::stockless(&state.db, &scan_match.product.id);

    // Weighed goods: ask for the weight instead of adding one piece.
    if scan_match.product.is_weighed {
        if !stockless && scan_match.product.stock_qty <= 0 {
            set_toast(
                ui,
                state,
                &format!("Omborda qoldiq tugagan: {} (0 {})!", scan_match.product.name, scan_match.product.unit_code()),
                true,
            );
            return;
        }
        open_weight_dialog(ui, state, &scan_match.product, WeightTarget::NewLine { product_id: scan_match.product.id.clone() }, 0);
        return;
    }

    let live_stock = scan_match.product.stock_qty;
    let sold_as_pack = scan_match.matched_pack_barcode && scan_match.product.pack_qty > 1;
    let add_base = if sold_as_pack {
        scan_match.product.pack_qty.max(1)
    } else {
        1
    };
    let already_in_cart = cart_base_qty_for_product(state.active_cart(), &scan_match.product.id);
    // Not enough stock does not block the scan: the sale itself then needs the owner's PIN (checkout).
    // Kafe: qoldiqsiz taom uchun ogohlantirish yo'q.
    if !stockless && already_in_cart.saturating_add(add_base) > live_stock {
        set_toast(ui, state, "Qoldiq yetarli emas: egasi PIN kerak", true);
    }

    let unit_price = if sold_as_pack {
        scan_match.product.effective_pack_sale_price()
    } else {
        scan_match.product.sale_price
    };

    ui.set_last_scanned_name(scan_match.product.name.clone().into());
    ui.set_last_scanned_price(format!("{} so'm", format_uzs(unit_price)).into());

    // Kafe: faqat oddiy qatorga (izohsiz, ostida variantlari yo'q) qo'shiladi. Do'konda `None` (avvalgi qoida).
    let cafe_mods = crate::callbacks::cafe::plain_merge_modifiers(&state.db);
    let cart = state.active_cart_mut();
    // If DataMatrix marking code is present, keep as separate line so each serial is tracked
    if marking_code.is_none() {
        if let Some(pos) = plain_merge_target(cart.as_slice(), &scan_match.product.id, sold_as_pack, cafe_mods.as_ref()) {
            cart[pos].product.stock_qty = live_stock;
            cart[pos].qty += 1;
            state.last_scanned_idx = Some(pos);
            refresh_cart_ui(ui, state);
            return;
        }
    }

    cart.push(CartLine { list_price: Default::default(),
        product: scan_match.product,
        sold_as_pack,
        qty: 1,
        marking_code,
        note: String::new(),
        combo: None, variant_id: None,
    });
    state.last_scanned_idx = Some(cart.len().saturating_sub(1));
    refresh_cart_ui(ui, state);
}

/// Skaner / oddiy plitka bitta dona qo'shganda qaysi qatorga qo'shiladi (`None` = yangi qator).
///
/// Do'kon (`cafe_mods = None`): avvalgidek shu mahsulotning (bir xil blok/dona) DataMatrix kodisiz BIRINCHI qatori.
/// Kafe (`Some(variant mahsulotlari)`): faqat "oddiy" qator — izohsiz, kodisiz, ostida variant qatorlari yo'q
/// (taom + `+ Pishloq` guruhiga oddiy taom qo'shilmaydi) va o'zi biror taom guruhidagi variant emas.
pub(crate) fn plain_merge_target(
    cart: &[CartLine],
    product_id: &str,
    sold_as_pack: bool,
    cafe_mods: Option<&std::collections::HashSet<String>>,
) -> Option<usize> {
    let same = |l: &CartLine| {
        l.product.id == product_id && l.sold_as_pack == sold_as_pack && l.marking_code.is_none() && l.variant_id.is_none()
    };
    let Some(mods) = cafe_mods else {
        return cart.iter().position(same);
    };
    let is_mod = |i: usize| cart.get(i).is_some_and(|l| mods.contains(&l.product.id));
    // Variant qatori guruhda: undan oldin (faqat variantlar orqali) taom qatori bor.
    let in_group = |i: usize| {
        let mut j = i;
        while j > 0 {
            j -= 1;
            if !is_mod(j) {
                return true;
            }
        }
        false
    };
    (0..cart.len()).find(|&i| {
        let l = &cart[i];
        same(l) && l.is_plain() && !is_mod(i + 1) && !(is_mod(i) && in_group(i))
    })
}

/// Kafe modifikator oynasi ("Qo'shish"): taom va tanlangan variantlar (`options`, oynadagi tartibda) savat oxiriga
/// YANGI qatorlar sifatida ketma-ket qo'shiladi, shu taomning boshqa qatoriga QO'SHILMAYDI — aks holda
/// "Lavash+Pishloq, Burger+Pishloq" savatda "Lavash, Pishloq x2, Burger" bo'lib, oshxona chekida variant boshqa taom
/// ostiga tushardi. Faqat savat oxiri aynan shu guruh bo'lsa (o'sha taom + o'sha variantlar, bir xil soni) guruh
/// soni 1 taga oshiriladi. Qoldiq hammasi uchun birga tekshiriladi (qoldiqsiz taom/variant tekshirilmaydi): biror
/// narsa yetmasa hech narsa qo'shilmaydi. `true` = qo'shildi.
/// Izoh qatorning o'zida (`CartLine::note`): izohli guruh yangi guruhni yutmaydi.
pub(crate) fn add_dish_with_options_to_cart(ui: &MainWindow, state: &mut AppState, dish: Product, options: Vec<Product>) -> bool {
    if dish.is_weighed {
        // Tarozidagi taom vazn oynasi orqali qo'shiladi (variantlarsiz, avvalgidek).
        add_matched_product_to_cart(ui, state, crate::db::products::ScanMatch { product: dish, matched_pack_barcode: false }, None);
        return false;
    }
    let mut need: Vec<(&Product, i64)> = Vec::new();
    for p in std::iter::once(&dish).chain(options.iter()) {
        match need.iter_mut().find(|(q, _)| q.id == p.id) {
            Some(entry) => entry.1 += 1,
            None => need.push((p, 1)),
        }
    }
    for (p, n) in &need {
        if crate::callbacks::cafe::stockless(&state.db, &p.id) {
            continue;
        }
        let in_cart = cart_base_qty_for_product(state.active_cart(), &p.id);
        if p.stock_qty.saturating_sub(in_cart) < *n {
            let msg = if p.stock_qty <= 0 {
                format!("Omborda qoldiq tugagan: {} (0 dona)!", p.name)
            } else {
                format!("Omborda faqat {} dona bor: {} (savatda: {} dona)!", p.stock_qty, p.name, in_cart)
            };
            set_toast(ui, state, &msg, true);
            return false;
        }
    }
    ui.set_last_scanned_name(dish.name.clone().into());
    ui.set_last_scanned_price(format!("{} so'm", format_uzs(dish.sale_price)).into());
    let idx = push_dish_group(state.active_cart_mut(), dish, options);
    state.last_scanned_idx = Some(idx);
    refresh_cart_ui(ui, state);
    true
}

/// Pure part of [`add_dish_with_options_to_cart`] (no stock checks): appends `[dish, options...]` as new one-piece
/// lines, or increments the group when the cart's LAST lines are exactly that group (same products in the same
/// order, all with the same piece count, no packs / DataMatrix / notes / weighed lines). Returns the dish line's index.
pub(crate) fn push_dish_group(cart: &mut Vec<CartLine>, dish: Product, options: Vec<Product>) -> usize {
    let n = 1 + options.len();
    if cart.len() >= n {
        let start = cart.len() - n;
        let tail = &cart[start..];
        let ids_match = tail[0].product.id == dish.id
            && tail[1..].iter().zip(options.iter()).all(|(l, o)| l.product.id == o.id);
        let k = tail[0].qty;
        let plain = tail
            .iter()
            .all(|l| !l.sold_as_pack && l.is_plain() && !l.product.is_weighed && l.qty == k);
        if ids_match && plain && k > 0 {
            let group = std::iter::once(dish).chain(options);
            for (line, live) in cart[start..].iter_mut().zip(group) {
                line.product.stock_qty = live.stock_qty;
                line.qty += 1;
            }
            return start;
        }
    }
    let idx = cart.len();
    cart.push(CartLine { list_price: Default::default(), product: dish, sold_as_pack: false, qty: 1, marking_code: None, note: String::new(), combo: None, variant_id: None });
    for product in options {
        cart.push(CartLine { list_price: Default::default(), product, sold_as_pack: false, qty: 1, marking_code: None, note: String::new(), combo: None, variant_id: None });
    }
    idx
}

/// Pure cart change behind the weight dialog / scale labels: validates the weight against the live stock and either
/// appends a new weighed line or replaces the weight of an existing one. Returns the affected line index.
pub(crate) fn apply_weight(
    cart: &mut Vec<CartLine>,
    target: &WeightTarget,
    live: &Product,
    grams: i64,
) -> Result<usize, String> {
    apply_weight_checked(cart, target, live, grams, true)
}

/// [`apply_weight`] with the stock limit optional: `check_stock = false` for a cafe stockless dish
/// (`callbacks::cafe::stockless`, e.g. "Shashlik 1 kg" sold by weight without warehouse stock). Shops always check.
pub(crate) fn apply_weight_checked(
    cart: &mut Vec<CartLine>,
    target: &WeightTarget,
    live: &Product,
    grams: i64,
    check_stock: bool,
) -> Result<usize, String> {
    if !live.is_weighed {
        return Err(format!("{} tarozida tortiladigan tovar emas", live.name));
    }
    if grams <= 0 {
        return Err("Vazn 0 dan katta bo'lishi kerak".to_string());
    }
    if grams > crate::weight::MAX_WEIGHT_G {
        return Err("Vazn juda katta".to_string());
    }
    if crate::weight::weighed_amount(live.sale_price, grams).is_none() {
        return Err("Summa juda katta — vaznni tekshiring".to_string());
    }
    let edited = match target {
        WeightTarget::EditLine { index } => Some(*index),
        WeightTarget::NewLine { .. } => None,
    };
    if let Some(i) = edited {
        match cart.get(i) {
            Some(l) if l.product.id == live.id => {}
            _ => return Err("Savat qatori topilmadi".to_string()),
        }
    }
    let others: i64 = cart
        .iter()
        .enumerate()
        .filter(|(i, l)| l.product.id == live.id && Some(*i) != edited)
        .map(|(_, l)| l.base_qty())
        .fold(0i64, i64::saturating_add);
    if check_stock && others.saturating_add(grams) > live.stock_qty {
        return Err(format!(
            "Omborda faqat {} bor: {} (savatda: {})",
            crate::weight::format_qty_stock(live.stock_qty, live.unit_code()),
            live.name,
            crate::weight::format_qty_stock(others, live.unit_code())
        ));
    }
    match edited {
        Some(i) => {
            let line = &mut cart[i];
            line.product = live.clone();
            line.qty = grams;
            line.sold_as_pack = false;
            Ok(i)
        }
        None => {
            cart.push(CartLine { list_price: Default::default(), product: live.clone(), sold_as_pack: false, qty: grams, marking_code: None, note: String::new(), combo: None, variant_id: None });
            Ok(cart.len() - 1)
        }
    }
}

/// Applies the typed digit/separator to the weight text of the dialog (`key`: digit, `,`/`.`, `BS`, `C`).
/// Never produces more than 3 decimals or 6 integer digits.
pub(crate) fn weight_input_key(buf: &str, key: &str) -> String {
    let mut out = buf.to_string();
    match key {
        "C" => out.clear(),
        "BS" => {
            out.pop();
        }
        "," | "." => {
            if !out.contains(',') {
                if out.is_empty() {
                    out.push('0');
                }
                out.push(',');
            }
        }
        d if d.len() == 1 && d.chars().all(|c| c.is_ascii_digit()) => {
            let (int_part, frac_part) = match out.split_once(',') {
                Some((i, f)) => (i.to_string(), Some(f.len())),
                None => (out.clone(), None),
            };
            match frac_part {
                Some(n) if n >= 3 => {}
                Some(_) => out.push_str(d),
                None if int_part == "0" => out = d.to_string(),
                None if int_part.len() < 6 => out.push_str(d),
                None => {}
            }
        }
        _ => {}
    }
    out
}

/// Opens the weight dialog for `product` (`initial_grams` pre-fills it when editing a line).
pub(crate) fn open_weight_dialog(ui: &MainWindow, state: &mut AppState, product: &Product, target: WeightTarget, initial_grams: i64) {
    state.weight_target = Some(target);
    state.weight_guard.open(std::time::Instant::now());
    ui.set_weight_title(product.name.clone().into());
    ui.set_weight_unit(product.unit_code().into());
    ui.set_weight_price_text(format!("{} so'm / {}", format_uzs(product.sale_price), product.unit_code()).into());
    let stock_text = if crate::callbacks::cafe::stockless(&state.db, &product.id) {
        "Qoldiqsiz taom".to_string()
    } else {
        format!("Omborda: {}", crate::weight::format_qty_stock(product.stock_qty, product.unit_code()))
    };
    ui.set_weight_stock_text(stock_text.into());
    ui.set_weight_input(if initial_grams > 0 { crate::weight::kg_edit_text(initial_grams) } else { String::new() }.into());
    ui.set_weight_error("".into());
    refresh_weight_dialog(ui, state);
    ui.set_weight_dialog_open(true);
}

/// The product the open dialog works on, fresh from the database (price and stock may have changed).
pub(crate) fn weight_dialog_product(state: &AppState) -> Option<Product> {
    let pid = match state.weight_target.as_ref()? {
        WeightTarget::NewLine { product_id } => product_id.clone(),
        WeightTarget::EditLine { index } => state.active_cart().get(*index)?.product.id.clone(),
    };
    state.db.get_product_by_id(&pid).ok()
}

/// Recomputes the live "weight x price = total" line of the dialog.
pub(crate) fn refresh_weight_dialog(ui: &MainWindow, state: &AppState) {
    let price = weight_dialog_product(state).map(|p| p.sale_price).unwrap_or(0);
    let text = match crate::weight::parse_kg(ui.get_weight_input().as_str()) {
        Ok(g) if g > 0 => match crate::weight::weighed_amount(price, g) {
            Some(total) => format!("{} so'm", format_uzs(total)),
            None => "Summa juda katta".to_string(),
        },
        _ => "0 so'm".to_string(),
    };
    ui.set_weight_total_text(text.into());
}

/// Confirms the dialog. Returns an error text to show inside the dialog (it stays open), or closes it.
pub(crate) fn confirm_weight_dialog(ui: &MainWindow, state: &mut AppState) {
    let grams = match crate::weight::parse_kg_positive(ui.get_weight_input().as_str()) {
        Ok(g) => g,
        Err(msg) => {
            ui.set_weight_error(msg.into());
            return;
        }
    };
    let (Some(target), Some(live)) = (state.weight_target.clone(), weight_dialog_product(state)) else {
        ui.set_weight_error("Tovar topilmadi".into());
        return;
    };
    // Kafe: qoldiqsiz taom (track_stock = 0) vazni qoldiq bilan cheklanmaydi. Do'konda doim false.
    let stockless = crate::callbacks::cafe::stockless(&state.db, &live.id);
    let result = apply_weight_checked(state.active_cart_mut(), &target, &live, grams, !stockless);
    match result {
        Ok(idx) => {
            state.last_scanned_idx = Some(idx);
            state.weight_target = None;
            ui.set_weight_dialog_open(false);
            ui.set_last_scanned_name(live.name.clone().into());
            ui.set_last_scanned_price(
                format!(
                    "{} x {} so'm",
                    crate::weight::format_qty_receipt(grams, live.unit_code()),
                    format_uzs(live.sale_price)
                )
                .into(),
            );
            refresh_cart_ui(ui, state);
        }
        Err(msg) => ui.set_weight_error(msg.into()),
    }
}

/// A scanned scale label: adds the product with the printed weight, no dialog.
fn add_scale_label_to_cart(ui: &MainWindow, state: &mut AppState, label: crate::weight::ScaleLabel) {
    let product = match state.db.find_weighed_by_plu(label.plu) {
        Ok(Some(p)) => p,
        Ok(None) => {
            set_toast(ui, state, &format!("Tarozi kodi topilmadi: PLU {}", label.plu), true);
            return;
        }
        Err(err) => {
            set_toast(ui, state, &format!("Qidirish xatosi: {err}"), true);
            return;
        }
    };
    if label.grams <= 0 {
        set_toast(ui, state, "Tarozi yorlig'ida vazn 0 — qayta tortib ko'ring", true);
        return;
    }
    let target = WeightTarget::NewLine { product_id: product.id.clone() };
    let stockless = crate::callbacks::cafe::stockless(&state.db, &product.id);
    match apply_weight_checked(state.active_cart_mut(), &target, &product, label.grams, !stockless) {
        Ok(idx) => {
            state.last_scanned_idx = Some(idx);
            ui.set_last_scanned_name(product.name.clone().into());
            ui.set_last_scanned_price(
                format!(
                    "{} x {} so'm",
                    crate::weight::format_kg_receipt(label.grams),
                    format_uzs(product.sale_price)
                )
                .into(),
            );
            refresh_cart_ui(ui, state);
        }
        Err(msg) => set_toast(ui, state, &msg, true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn product(id: &str, weighed: bool, stock: i64, price: i64) -> Product {
        Product {
            id: id.into(),
            name: format!("Tovar {id}"),
            barcode: format!("bc-{id}"),
            pack_barcode: None,
            category: "Mevalar".into(),
            pack_qty: 1,
            stock_qty: stock,
            min_stock_qty: 0,
            cost_price: price / 2,
            sale_price: price,
            pack_sale_price: None,
            is_marked: false,
            is_active: true,
            created_at: String::new(),
            updated_at: String::new(),
            sku: "1".into(),
            is_weighed: weighed,
            unit: if weighed { "kg" } else { "dona" }.into(),
            min_qty: 0,
            max_qty: 0,
        }
    }

    fn new_line(id: &str) -> WeightTarget {
        WeightTarget::NewLine { product_id: id.into() }
    }

    #[test]
    fn modifier_groups_stay_under_their_own_dish() {
        let lavash = product("lavash", false, 0, 28_000);
        let burger = product("burger", false, 0, 30_000);
        let cheese = product("pishloq", false, 0, 3_000);
        let sauce = product("sous", false, 0, 1_000);
        let ids = |cart: &[CartLine]| cart.iter().map(|l| (l.product.id.clone(), l.qty)).collect::<Vec<_>>();
        let mut cart: Vec<CartLine> = Vec::new();
        assert_eq!(push_dish_group(&mut cart, lavash.clone(), vec![cheese.clone()]), 0);
        assert_eq!(push_dish_group(&mut cart, burger.clone(), vec![cheese.clone()]), 2);
        // "Lavash+Pishloq, Burger+Pishloq": the second Pishloq is NOT merged into the first one
        assert_eq!(
            ids(&cart),
            vec![("lavash".into(), 1), ("pishloq".into(), 1), ("burger".into(), 1), ("pishloq".into(), 1)]
        );
        // the same group again right after itself: the group's counts go up
        assert_eq!(push_dish_group(&mut cart, burger.clone(), vec![cheese.clone()]), 2);
        assert_eq!(ids(&cart)[2..], [("burger".to_string(), 2), ("pishloq".to_string(), 2)]);
        // a different option set, or a dish that is not the last group: new lines
        assert_eq!(push_dish_group(&mut cart, burger.clone(), vec![sauce.clone()]), 4);
        assert_eq!(push_dish_group(&mut cart, lavash.clone(), vec![cheese.clone()]), 6);
        assert_eq!(cart.len(), 8);
        assert_eq!(ids(&cart)[6..], [("lavash".to_string(), 1), ("pishloq".to_string(), 1)]);
        // a dish without options merges only into a last line of the same dish
        assert_eq!(push_dish_group(&mut cart, lavash.clone(), vec![]), 8);
        assert_eq!(push_dish_group(&mut cart, lavash, vec![]), 8);
        assert_eq!(cart[8].qty, 2);
        assert!(cart.iter().all(|l| !l.sold_as_pack && l.marking_code.is_none()));
    }

    fn piece(p: &Product) -> CartLine {
        CartLine { list_price: Default::default(), product: p.clone(), sold_as_pack: false, qty: 1, marking_code: None, note: String::new(), combo: None, variant_id: None }
    }

    #[test]
    fn a_plain_add_in_a_cafe_joins_only_a_plain_line() {
        let lavash = product("lavash", false, 0, 28_000);
        let cheese = product("pishloq", false, 0, 3_000);
        let cola = product("cola", false, 10, 8_000);
        let mods: std::collections::HashSet<String> = ["pishloq".to_string()].into_iter().collect();
        let cafe = Some(&mods);

        // Lavash + Pishloq (dish with an option under it), then a "piyozsiz" lavash.
        let mut noted = piece(&lavash);
        noted.note = "piyozsiz".into();
        let mut cart = vec![piece(&lavash), piece(&cheese), noted, piece(&cola)];
        assert_eq!(plain_merge_target(&cart, "lavash", false, cafe), None, "neither the dish group nor the noted line");
        // A plain lavash line appears: the next plain add joins exactly that one.
        cart.push(piece(&lavash));
        assert_eq!(plain_merge_target(&cart, "lavash", false, cafe), Some(4));
        assert_eq!(plain_merge_target(&cart, "cola", false, cafe), Some(3));
        // An option line that belongs to a dish is not a plain cheese line; a standalone one at the top is.
        assert_eq!(plain_merge_target(&cart, "pishloq", false, cafe), None);
        let top = vec![piece(&cheese), piece(&cola)];
        assert_eq!(plain_merge_target(&top, "pishloq", false, cafe), Some(0));
        // Packs and DataMatrix lines never match a piece add.
        let mut marked = piece(&cola);
        marked.marking_code = Some("010478".into());
        let mut pack = piece(&cola);
        pack.sold_as_pack = true;
        let cart = vec![marked, pack];
        assert_eq!(plain_merge_target(&cart, "cola", false, cafe), None);
        assert_eq!(plain_merge_target(&cart, "cola", true, cafe), Some(1));
        // Cafe without the modifiers module (no option products known): only notes and codes matter.
        let none = std::collections::HashSet::new();
        let cart = vec![piece(&lavash), piece(&cheese)];
        assert_eq!(plain_merge_target(&cart, "lavash", false, Some(&none)), Some(0));
    }

    #[test]
    fn a_shop_keeps_merging_into_the_first_line_of_the_product() {
        let cola = product("cola", false, 10, 8_000);
        let cheese = product("pishloq", false, 10, 3_000);
        let mut marked = piece(&cola);
        marked.marking_code = Some("010478".into());
        let mut pack = piece(&cola);
        pack.sold_as_pack = true;
        // Shop rule: the first unmarked line of the same product and pack mode, whatever follows it.
        let cart = vec![marked, pack, piece(&cola), piece(&cheese), piece(&cola)];
        assert_eq!(plain_merge_target(&cart, "cola", false, None), Some(2));
        assert_eq!(plain_merge_target(&cart, "cola", true, None), Some(1));
        assert_eq!(plain_merge_target(&cart, "pishloq", false, None), Some(3));
        assert_eq!(plain_merge_target(&cart, "suv", false, None), None);
    }

    #[test]
    fn a_dish_group_with_a_note_does_not_absorb_the_next_one() {
        let burger = product("burger", false, 0, 30_000);
        let cheese = product("pishloq", false, 0, 3_000);
        let mut cart: Vec<CartLine> = Vec::new();
        assert_eq!(push_dish_group(&mut cart, burger.clone(), vec![cheese.clone()]), 0);
        cart[0].note = "achchiq".into();
        // The same Burger + Pishloq again: a new group, the noted one keeps qty 1.
        assert_eq!(push_dish_group(&mut cart, burger.clone(), vec![cheese.clone()]), 2);
        assert_eq!(cart.iter().map(|l| l.qty).collect::<Vec<_>>(), [1, 1, 1, 1]);
        assert_eq!(cart[2].note, "");
        // ...and a third identical plain group joins the plain one.
        assert_eq!(push_dish_group(&mut cart, burger, vec![cheese]), 2);
        assert_eq!(cart.iter().map(|l| l.qty).collect::<Vec<_>>(), [1, 1, 2, 2]);
    }

    #[test]
    fn a_litre_product_takes_partial_quantities_and_names_its_unit() {
        let mut litre = product("l1", true, 5_000, 8_000);
        litre.unit = "litr".into();
        let mut cart: Vec<CartLine> = Vec::new();
        assert_eq!(apply_weight(&mut cart, &new_line("l1"), &litre, 1_250), Ok(0));
        assert_eq!((cart[0].qty, cart[0].line_total()), (1_250, 10_000));
        let err = apply_weight(&mut cart, &new_line("l1"), &litre, 4_000).unwrap_err();
        assert!(err.contains("5 litr") && err.contains("1,25 litr"), "{err}");
    }

    #[test]
    fn weighed_cart_line_totals_use_grams_and_non_weighed_do_not_change() {
        let mut cart: Vec<CartLine> = Vec::new();
        let apple = product("a", true, 20_000, 12_000);
        apply_weight(&mut cart, &new_line("a"), &apple, 1_250).expect("add");
        assert_eq!((cart[0].qty, cart[0].base_qty(), cart[0].unit_price(), cart[0].line_total()), (1_250, 1_250, 12_000, 15_000));
        let water = product("w", false, 10, 3_000);
        cart.push(CartLine { list_price: Default::default(), product: water, sold_as_pack: false, qty: 3, marking_code: None, note: String::new(), combo: None, variant_id: None });
        assert_eq!(cart[1].line_total(), 9_000);
        let subtotal: i64 = cart.iter().map(CartLine::line_total).sum();
        assert_eq!(subtotal, 24_000);
    }

    #[test]
    fn editing_the_weight_of_a_line_replaces_it_and_checks_stock_in_grams() {
        let apple = product("a", true, 3_000, 12_000);
        let mut cart: Vec<CartLine> = Vec::new();
        assert_eq!(apply_weight(&mut cart, &new_line("a"), &apple, 1_000), Ok(0));
        assert_eq!(apply_weight(&mut cart, &new_line("a"), &apple, 1_500), Ok(1));
        // Edit line 0 from 1 kg to 1,5 kg: others hold 1,5 kg, total 3 kg = stock -> allowed.
        assert_eq!(apply_weight(&mut cart, &WeightTarget::EditLine { index: 0 }, &apple, 1_500), Ok(0));
        assert_eq!(cart[0].qty, 1_500);
        assert_eq!(cart.len(), 2);
        // 1,501 kg would exceed the stock of 3 kg.
        let err = apply_weight(&mut cart, &WeightTarget::EditLine { index: 0 }, &apple, 1_501).unwrap_err();
        assert!(err.contains("3 kg"), "{err}");
        assert_eq!(cart[0].qty, 1_500, "failed edit changes nothing");
        // New portion over the remaining stock is refused, a small one is fine.
        assert!(apply_weight(&mut cart, &new_line("a"), &apple, 1).is_err());
        // Invalid input.
        assert!(apply_weight(&mut cart, &new_line("a"), &apple, 0).is_err());
        assert!(apply_weight(&mut cart, &new_line("a"), &apple, -5).is_err());
        assert!(apply_weight(&mut cart, &WeightTarget::EditLine { index: 9 }, &apple, 10).is_err());
        let plain = product("p", false, 10, 100);
        assert!(apply_weight(&mut cart, &new_line("p"), &plain, 5).is_err(), "only weighed goods use the dialog");
        // Absurd weight/price combos are rejected, never wrapped.
        let gold = product("g", true, crate::weight::MAX_WEIGHT_G, i64::MAX);
        assert!(apply_weight(&mut cart, &new_line("g"), &gold, 5_000).is_err());
    }

    #[test]
    fn a_stockless_weighed_dish_skips_only_the_stock_limit() {
        // "Shashlik 1 kg": weighed, no warehouse stock (cafe `track_stock = 0`).
        let shashlik = product("s", true, 0, 120_000);
        let mut cart: Vec<CartLine> = Vec::new();
        assert!(apply_weight(&mut cart, &new_line("s"), &shashlik, 500).is_err(), "shops keep the stock limit");
        assert_eq!(apply_weight_checked(&mut cart, &new_line("s"), &shashlik, 500, false), Ok(0));
        assert_eq!(apply_weight_checked(&mut cart, &WeightTarget::EditLine { index: 0 }, &shashlik, 1_500, false), Ok(0));
        assert_eq!((cart[0].qty, cart[0].line_total()), (1_500, 180_000));
        // The other rules still apply.
        assert!(apply_weight_checked(&mut cart, &new_line("s"), &shashlik, 0, false).is_err());
        assert!(apply_weight_checked(&mut cart, &new_line("s"), &shashlik, crate::weight::MAX_WEIGHT_G + 1, false).is_err());
    }

    #[test]
    fn weight_keypad_input_rules() {
        let type_keys = |keys: &[&str]| keys.iter().fold(String::new(), |b, k| weight_input_key(&b, k));
        assert_eq!(type_keys(&["1", ",", "2", "5", "0"]), "1,250");
        assert_eq!(type_keys(&["1", ".", "2", "5", "0", "9"]), "1,250", "3 decimals max");
        assert_eq!(type_keys(&[",", "5"]), "0,5");
        assert_eq!(type_keys(&["0", "0", "7"]), "7", "no leading zeros");
        assert_eq!(type_keys(&["1", ",", ",", "2"]), "1,2", "one separator only");
        assert_eq!(type_keys(&["1", "2", "3", "4", "5", "6", "7"]), "123456", "6 integer digits max");
        assert_eq!(type_keys(&["1", "2", "BS"]), "1");
        assert_eq!(type_keys(&["1", ",", "5", "BS", "BS"]), "1");
        assert_eq!(type_keys(&["1", "2", "C"]), "");
        assert_eq!(type_keys(&["a", "-", "+", "\n"]), "", "other keys are ignored");
        // What the keypad produces is always accepted by the parser.
        assert_eq!(crate::weight::parse_kg(&type_keys(&["1", ",", "2", "5"])), Ok(1_250));
    }
}

#[cfg(test)]
mod drift_tests {
    use super::*;
    use crate::db::products::UpsertProductInput;

    fn product(db: &Database, barcode: &str, stock: i64) -> Product {
        db.upsert_product(UpsertProductInput {
            id: None,
            name: format!("Tovar {barcode}"),
            barcode: barcode.into(),
            pack_barcode: None,
            category: "T".into(),
            pack_qty: 1,
            stock_qty: stock,
            min_stock_qty: 1,
            cost_price: 1_000,
            sale_price: 2_000,
            pack_sale_price: None,
            is_marked: false,
        })
        .expect("product")
    }

    fn line(p: &Product, qty: i64) -> CartLine {
        CartLine { list_price: Default::default(), product: p.clone(), sold_as_pack: false, qty, marking_code: None, note: String::new(), combo: None, variant_id: None }
    }

    fn set(db: &Database, sql: &str, id: &str, v: i64) {
        db.with_conn(|c| {
            c.execute(sql, rusqlite::params![v, id])?;
            Ok(())
        })
        .expect("update");
    }

    #[test]
    fn an_unchanged_cart_has_no_drift() {
        let db = Database::open_in_memory().expect("db");
        let p = product(&db, "4780000000011", 10);
        let live = db.get_product_by_id(&p.id).expect("live");
        assert_eq!(cart_drift(&db, &[line(&live, 4)]), 0);
    }

    #[test]
    fn another_kassa_changing_the_price_is_drift_and_nothing_is_modified_but_lower_stock_is_not() {
        let db = Database::open_in_memory().expect("db");
        let p = product(&db, "4780000000012", 10);
        let live = db.get_product_by_id(&p.id).expect("live");
        let cart = vec![line(&live, 4)];

        set(&db, "UPDATE products SET stock_qty = ?1 WHERE id = ?2", &p.id, 3);
        assert_eq!(cart_drift(&db, &cart), 0, "only 3 left but the cart wants 4: owner PIN at checkout, not drift");
        assert_eq!(cart_oversold(&db, &cart), vec![p.name.clone()]);
        assert_eq!(cart[0].qty, 4, "the cart is not rewritten");

        set(&db, "UPDATE products SET stock_qty = ?1 WHERE id = ?2", &p.id, 10);
        assert_eq!(cart_drift(&db, &cart), 0);
        set(&db, "UPDATE products SET sale_price = ?1 WHERE id = ?2", &p.id, 2_500);
        assert_eq!(cart_drift(&db, &cart), 1, "the sale price changed");
    }

    #[test]
    fn two_lines_of_one_product_share_the_stock() {
        let db = Database::open_in_memory().expect("db");
        let p = product(&db, "4780000000013", 5);
        let live = db.get_product_by_id(&p.id).expect("live");
        let cart = vec![line(&live, 3), line(&live, 3)];
        assert_eq!(cart_drift(&db, &cart), 0, "the second line goes over the stock: owner PIN, not drift");
        assert_eq!(cart_oversold(&db, &cart), vec![p.name.clone()], "the two lines add up");
    }

    #[test]
    fn combo_lines_follow_the_live_definition_and_count_their_components() {
        use crate::cafe::combos::{ComboSlotInput, ComboSlotPick, ComboSwapInput};
        let db = Database::open_in_memory().expect("db");
        let mut f = crate::cafe::features::CafeFeatures::preset("fastfood");
        f.combos = true;
        f.save(&db).expect("features");
        let fries = product(&db, "4780000000101", 2);
        let cola = product(&db, "4780000000102", 10);
        let fanta = product(&db, "4780000000103", 10);
        let kombo = product(&db, "4780000000104", 0);
        let slots = |surcharge: i64| {
            vec![
                ComboSlotInput { name: String::new(), qty: 1, default_product_id: fries.id.clone(), swaps: vec![] },
                ComboSlotInput {
                    name: String::new(),
                    qty: 1,
                    default_product_id: cola.id.clone(),
                    swaps: vec![ComboSwapInput { product_id: fanta.id.clone(), surcharge }],
                },
            ]
        };
        db.cafe_combo_save(&kombo.id, &slots(3_000)).expect("combo");
        let live_kombo = db.get_product_by_id(&kombo.id).expect("live");
        let picks = vec![ComboSlotPick { slot_no: 1, product_id: fanta.id.clone(), surcharge: None }];
        let mut l = line(&live_kombo, 1);
        l.combo = db.cafe_combo_live_pick(&kombo.id, &picks, false).expect("read");
        assert!(l.combo.is_some());
        assert_eq!(cart_drift(&db, &[l.clone()]), 0);
        assert_eq!(l.unit_price(), 5_000, "2 000 + Fanta 3 000");

        // another kassa changes the surcharge: the line keeps its add-time surcharge (the pick carries the snapshot,
        // checkout charges the same), so there is no drift
        assert_eq!(l.combo.as_ref().map(|c| c.slot_picks()), Some(vec![ComboSlotPick { slot_no: 1, product_id: fanta.id.clone(), surcharge: Some(3_000) }]));
        db.cafe_combo_save(&kombo.id, &slots(5_000)).expect("combo");
        assert_eq!(cart_drift(&db, &[l.clone()]), 0);
        let mut fixed = l.clone();
        assert!(!refresh_combo_line(&db, &mut fixed), "nothing to change");
        assert_eq!(fixed.unit_price(), 5_000);
        // a NEW line picks the live surcharge
        let fresh = db.cafe_combo_live_pick(&kombo.id, &picks, false).expect("read").expect("combo");
        assert_eq!(fresh.surcharge(), 5_000);

        // the picked swap is deactivated: the line falls back to the default (no surcharge), visibly
        set(&db, "UPDATE products SET is_active = ?1 WHERE id = ?2", &fanta.id, 0);
        assert_eq!(cart_drift(&db, &[fixed.clone()]), 1);
        assert!(refresh_combo_line(&db, &mut fixed));
        assert_eq!(fixed.unit_price(), 2_000);
        assert_eq!(fixed.combo.as_ref().map(|c| c.items[1].product_id.clone()), Some(cola.id.clone()));

        // components count toward oversell (the combo product itself is stockless): 3 combos need 3 fries, 2 left
        let mut three = fixed.clone();
        three.qty = 3;
        assert_eq!(cart_oversold(&db, &[three]), vec![fries.name.clone()]);
        // a scanned combo (no picks) counts its default components too, added up with a plain line of the product
        let fries_live = db.get_product_by_id(&fries.id).expect("live");
        assert!(cart_oversold(&db, &[line(&live_kombo, 1), line(&fries_live, 1)]).is_empty(), "exactly the stock");
        assert_eq!(cart_oversold(&db, &[line(&live_kombo, 2), line(&fries_live, 1)]), vec![fries.name.clone()]);

        // the module is switched off while the combo sits in the cart: checkout sells it plainly, so does the cart
        f.combos = false;
        f.save(&db).expect("features");
        assert_eq!(cart_drift(&db, &[fixed.clone()]), 1);
        assert!(refresh_combo_line(&db, &mut fixed));
        assert!(fixed.combo.is_none());
        assert_eq!(fixed.unit_price(), 2_000);
        assert!(cart_oversold(&db, &[line(&live_kombo, 5)]).is_empty(), "stockless dish, no components any more");
    }

    #[test]
    fn oversell_decision_is_pure_and_adds_lines_of_one_product() {
        let l = |id: &str, stock: i64, qty: i64| (id.to_string(), format!("T{id}"), stock, qty);
        assert!(oversold_names(&[l("a", 5, 5), l("b", 0, 0)]).is_empty(), "exactly the stock is fine");
        assert_eq!(oversold_names(&[l("a", 5, 6)]), vec!["Ta".to_string()]);
        assert_eq!(oversold_names(&[l("a", 5, 3), l("a", 5, 3)]), vec!["Ta".to_string()], "lines add up");
        assert_eq!(oversold_names(&[l("a", 0, 1)]), vec!["Ta".to_string()], "zero stock");
        assert_eq!(oversold_names(&[l("a", -2, 1)]), vec!["Ta".to_string()], "already negative");
        let over = vec!["Ta".to_string()];
        assert!(oversell_needs_owner_pin(&over, false));
        assert!(!oversell_needs_owner_pin(&over, true), "the owner selling needs no second PIN");
        assert!(!oversell_needs_owner_pin(&[], false));
    }
}
