# V2 kafe — 4-bosqich: kombo to'plamlar (2026-12-26)

Modul switchi: `combos` ("Kombo to'plamlar"). Ishlaydi faqat fast-food / kafe + `combos` + "Qoldiqsiz taomlar"
(`sell_without_stock`) yoqilganda — server ham qoldiqsiz mahsulotni shu qoida bilan ayirmaydi. Aks holda kombo mahsuloti
oddiy taom bo'lib sotiladi. Do'kon uchun inert (jadvallar bo'sh, payloadlar o'zgarmagan).

## Model
Kombo = oddiy sotiladigan mahsulot ("Kombo 1", narx 45 000, kategoriya, plitka, MXIK) + bo'limlar:
```sql
cafe_combo_slots (combo_id, slot_no, name, qty, default_product_id, PRIMARY KEY (combo_id, slot_no))
cafe_combo_swaps (combo_id, slot_no, product_id, surcharge, sort_order, PRIMARY KEY (combo_id, slot_no, product_id))
cafe_combo_usage (sale_id, product_id, qty_base)        -- sotuv haqiqatda ayirgan qoldiqli komponentlar (vozvrat uchun)
cafe_order_lines.components TEXT ''                      -- JSON [{product_id, name, qty}] (kombo qatori tarkibi)
```
Kod: `desktop/src/cafe/combos.rs`, UI `desktop/ui/cafe/cafe_combos.slint` + `desktop/src/callbacks/cafe_combos.rs`.
Saqlanganda kombo mahsuloti `track_stock = 0` bo'ladi. Komponent: faol, tarozisiz, markirovkasiz, o'zi kombo emas.

## Chek va fiskal
Kombo chekda BITTA narxli qator (`unit_price` = kombo narxi + tanlangan almashtirishlar qo'shimcha narxi, kombo MXIK'i) —
fiskal chekda bitta mahsulot. Tarkibi ostida narxsiz, chekinish bilan (`     - Burger`). Tarkib sotuv qatoriga emas,
kafe buyurtma qatoriga (`CafeOrderLine.components`, sync payloadida faqat bo'sh bo'lmasa) yoziladi; oshxona cheki ham undan
foydalanadi (`      - Kartoshka fri x2`). Modifikatorlardan farqi: modifikator variantlari alohida narxli qatorlar (yashirin
mahsulotlar), kombo komponentlari esa narxsiz — fiskal chekda bitta qator bo'lishi uchun.

## Sotuv / qoldiq / foyda
- Kassa: plitka bosilganda almashtiriladigan bo'limi bo'lsa tanlov oynasi (har bo'limda bitta, radio), aks holda standart
  tarkib bilan. Savat qatorida `CartLine.combo` (nomi "Kombo 1 (Burger, Fri, Fanta (+3 000))"); kutayotgan chekda
  `HeldLine.combo` (slot tanlovlari). Bir xil tarkib = bitta qator (soni oshadi).
- Checkout: tanlov `CafeOrderMeta.combos` (`item_index` + slot tanlovlari) orqali keladi; narx va qo'shimcha narx bazadagi
  ta'rifdan olinadi. Tanlovsiz kombo (skaner, stol savati, ofitsiant telefoni) standart tarkib bilan sotiladi.
- `unit_cost` = Σ komponent tannarxi × soni (texnik kartali qoldiqsiz taom — porsiya tannarxi).
- Qoldiqli komponent oddiy savat qatori kabi tekshiriladi (yetmasa sotuv rad etiladi, egasi PIN bilan ruxsat bersa o'tadi),
  aniq ayiriladi, `cafe_combo_usage` + `stock_adjust` (sabab `kombo`). Texnik kartali qoldiqsiz komponent — retsept yo'li
  (`retsept` hodisalari, `cafe_recipe_usage`). Vozvrat ikkalasini ham aynan qaytaradi.

## Stollar va telefon
Stol savati kombo tanlovini saqlamaydi: stolga bog'langan chekda kombo standart tarkib bilan qo'shiladi (toast aytadi).
Ofitsiant telefoni menyusida kombo oddiy taom (narxi kombo narxi, `combo_items` — standart tarkib nomlari, ma'lumot uchun);
to'lovda standart tarkib bilan sotiladi, stolning oshxona bosqichida tarkibi chiqadi. Almashtirish faqat kassada.

## Sinxronizatsiya
`cafe_config` kind `combo`, key = kombo mahsulot id, data `{product_id, slots: [{name, qty, default_product_id,
swaps: [{product_id, surcharge}]}]}`, null = kombo emas. LWW, noma'lum mahsulot — deferred. Backend: kind whitelist'ga
qo'shildi (`models.CafeConfigCombo`).

## Egasi uchun yo'l
Sozlamalar > Biznes turi va modullar: "Kombo to'plamlar" va "Qoldiqsiz taomlar" yoqing → Ombor > yangi mahsulot "Kombo 1"
(narx, kategoriya) saqlang → formadagi "4 · KAFE MENYUSI" > "Kombo tarkibi" → o'ngdan taom tanlang (har biri yangi bo'lim),
bo'limda "+ Almashtirish qo'shish" → taom tanlang va qo'shimcha narx yozing → Saqlash.
