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
- Checkout: tanlov `CafeOrderMeta.combos` (`item_index` + slot tanlovlari) orqali keladi; tarkib bazadagi jonli
  ta'rifdan aniqlanadi, qo'shimcha narx esa tanlovdagi QO'SHILGAN PAYTDAGI narx (`ComboSlotPick.surcharge`, tanlov hali
  shu almashtirishga to'g'ri kelsa; `combos::slot_surcharge` — savat va checkout bir xil qoida). Snapshot'siz tanlov
  (eski saqlangan qatorlar) — jonli narx. Tanlovsiz kombo (skaner, eski telefon) standart tarkib bilan sotiladi.
- `unit_cost` = Σ komponent tannarxi × soni (texnik kartali qoldiqsiz taom — porsiya tannarxi).
- Qoldiqli komponent oddiy savat qatori kabi tekshiriladi (yetmasa sotuv rad etiladi, egasi PIN bilan ruxsat bersa o'tadi),
  aniq ayiriladi, `cafe_combo_usage` + `stock_adjust` (sabab `kombo`). Texnik kartali qoldiqsiz komponent — retsept yo'li
  (`retsept` hodisalari, `cafe_recipe_usage`). Vozvrat ikkalasini ham aynan qaytaradi.

## Stollar va telefon
Stol savatida ham kassir tanlov oynasini ko'radi (fast-food savatidagi oyna). Tanlov ochiq buyurtma qatoriga yoziladi:
`cafe_open_order_lines.combo_picks TEXT ''` (JSON `[{slot_no, product_id, surcharge?}]`, `combos::picks_key` — slot
bo'yicha tartiblangan, har slotda bitta). Faqat ALMASHTIRILGAN bo'limlar saqlanadi, har biri qo'shilgan paytdagi
qo'shimcha narxi bilan (`surcharge`; eski qatorlarda yo'q — jonli narx, format orqaga mos). Standart tanlangan bo'lim
saqlanmaydi: hammasi standart = `''` — kassa qo'shgan standart kombo, telefon tanlovsiz yuborgani va telefon hammasini
standart tanlab yuborgani bitta qatorga qo'shiladi. Stol savati qayta yuklanganda `CartLine.combo` jonli ta'rifdan
tiklanadi (`cafe_combo_live_pick`), narx snapshot'dan — egasi keyin qo'shimcha narxni o'zgartirsa stoldagi qator narxi
o'zgarmaydi. Kombo umuman aniqlanmasa (modul o'chgan, ta'rif o'chirilgan) saqlangan tanlov o'zgarmasdan qoladi
(`combos::unresolved_pick`, qo'shimcha narxsiz — checkout oddiy mahsulot sifatida sotadi), savat saqlanganda `''`
yozilmaydi. To'lov oldidan savat "o'zgargan" tekshiruvi esa bunday qatorni oddiy qatorga aylantiradi (checkout kabi).
Tanlov stol savatini birlashtirish kalitining bir qismi (boshqa tarkib = boshqa qator), oshxona bosqichi tanlangan
tarkibni chiqaradi, to'lovda tanlov `CafeOrderMeta.combos` orqali ketadi.

**Bitta stop qoidasi (kassa, `waiter_combo_picks`):** kombo qaysi komponentlardan yig'ilsa (tanlangan almashtirish,
tanlanmagan bo'limda standart) — birortasi stop-listda bo'lsa POST 422 (o'zbekcha xabar, "\"Kombo\" tarkibi"),
tanlov yuborilganmi-yo'qmi farqi yo'q. Eski telefonlar (tanlov yubormaydi) standart komponenti to'xtatilgan komboni
endi buyura olmaydi: xabar "Kassada boshqa tarkib bilan qo'shing yoki ilovani yangilang" deydi (almashtirishsiz kombo —
"Buyurtmadan olib tashlang"). Bu ataylab: avval bunday buyurtma qabul qilinib, oshxonaga tugagan taom ketardi.
Stop-list bo'sh bo'lsa oddiy taomlar uchun hech qanday qo'shimcha so'rov yo'q.

Ofitsiant telefoni: menyuda kombo `combo_items` (standart tarkib nomlari) + almashtiriladigan bo'limi bo'lsa `combo_slots`
(`[{slot_no, name, qty, choices: [{product_id, name, surcharge, is_default, available}]}]`). `POST /api/v1/cafe/orders`
qatorida ixtiyoriy `combo_picks: [{slot_no, product_id}]`: server ta'rifga qarshi tekshiradi (slot mavjud, bir marta,
mahsulot shu slot tanlovi, faol, almashtirish tugamagan, stop-listda emas; kombo bo'lmagan taomga tanlov — 422) va
kassa tanlovi bilan bir xil kanonik shaklda saqlaydi (faqat almashtirishlar, qo'shimcha narx snapshot'i bilan; telefon
yuborgan narx e'tiborga olinmaydi). Maydon yo'q = standart tarkib: eski telefonlar
avvalgidek ishlaydi. Buyurtma javobida tanlovli qatorda `combo_items` va `combo_picks`; narx qo'shimcha narx bilan.
Flutter ilovasi: almashtiriladigan bo'limli kombo bosilganda pastki oyna (har bo'limda standart oldindan tanlangan,
almashtirishlar "+3 000 so'm" bilan, tugaganlari o'chiq) → "Qo'shish". Standart stop-listda bo'lsa faqat qo'shimcha
narxsiz (0) sotuvdagi almashtirish oldindan tanlanadi; bunday bo'lmasa hech narsa tanlanmaydi, "standart tugagan —
boshqasini tanlang" yoziladi va ofitsiant tanlamaguncha "Qo'shish" o'chiq (narx ofitsiant bilmasdan oshmasin); faqat almashtiriladigan bo'limlar `combo_picks`da
yuboriladi (qolganini server standart bilan to'ldiradi). Savatda va "Buyurtma" bo'limida tanlangan tarkib qator ostida,
narx server javobidan. Bir xil kombo boshqa tanlov bilan = alohida qator. 422 xabari snackbar'da. Bo'limsiz kombo — darhol
qo'shiladi (avvalgidek); eski kassa `combo_slots` yubormasa ham shunday.

## Sinxronizatsiya
`cafe_config` kind `combo`, key = kombo mahsulot id, data `{product_id, slots: [{name, qty, default_product_id,
swaps: [{product_id, surcharge}]}]}`, null = kombo emas. LWW, noma'lum mahsulot — deferred. Backend: kind whitelist'ga
qo'shildi (`models.CafeConfigCombo`).

## Egasi uchun yo'l
Sozlamalar > Biznes turi va modullar: "Kombo to'plamlar" va "Qoldiqsiz taomlar" yoqing → Ombor > yangi mahsulot "Kombo 1"
(narx, kategoriya) saqlang → formadagi "4 · KAFE MENYUSI" > "Kombo tarkibi" → o'ngdan taom tanlang (har biri yangi bo'lim),
bo'limda "+ Almashtirish qo'shish" → taom tanlang va qo'shimcha narx yozing → Saqlash.
