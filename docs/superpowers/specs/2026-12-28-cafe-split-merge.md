# V2 kafe — hisobni bo'lish, stollarni birlashtirish, qatorni ko'chirish (2026-12-28)

Tadqiqot (`docs/research/2026-12-28-open-source-pos.md`, 1- va 2-band) eng katta yetishmayotgan imkoniyat sifatida
"split bill" va "merge tables" ni ko'rsatdi. Bugungacha butun buyurtmani boshqa stolga ko'chirish mumkin edi, to'lov
esa faqat usullar bo'yicha (naqd + karta) bo'linardi.

Inert: faqat `tables` moduli yoqilgan kafe / fast-food (menyu plitkalari bilan) — do'kon va stolsiz fast-food uchun
hech narsa o'zgarmaydi. Yangi `CafeOrderMeta.open_order_take` maydoni bo'sh bo'lsa serializatsiya qilinmaydi
(`skip_serializing_if`), sotuv / sinxron payloadlari bayt-ba-bayt avvalgidek.

## Egasi / kassir uchun (UI yo'li)
Kassa > menyu ekrani > **Stollar** (yoki "STOL 5" tugmasi) > stolni tanlang > xaritani qayta oching. Yuqoridagi
"Kassada: STOL 5" panelida yangi tugmalar:

1. **"Bo'lish"** — "Hisobni bo'lish" oynasi. Har qator (taom + uning `+ ` variantlari bitta qator) uchun `−` / `+`
   (48 px) va "Hammasi". Pastda tanlangan summa.
   - **"Alohida chek"**: tanlangan qism yangi chek slotiga o'tadi (STOL 5 cheki joyida qoladi). Kassir uni odatdagidek
     NAQD / KARTA / Aralash bilan to'laydi — alohida fiskal chek, alohida sotuv. To'langan qism stoldan ayiriladi,
     qolgani stolda qoladi. Hammasi shu yo'l bilan to'lansa stol bo'shaydi.
   - **"Ko'chirish"**: tanlangan qism boshqa stolga ko'chadi — xaritada stolni bosing (bo'sh stol = yangi buyurtma,
     band stol = shu buyurtmaga qo'shiladi).
   - **"Teng bo'lish"** varag'i: mehmonlar soni `−` N `+` (2..20). Ro'yxat: har mehmon ulushi (jami / N, qoldiq
     oxirgisiga). Har ulush uchun "Naqd" / "Karta" bosiladi (pul olindi deb belgilanadi, "Qaytarish" bilan bekor).
     Hamma ulush belgilangach **"Yakunlash"**: bitta sotuv, Karta = karta ulushlari yig'indisi, qolgani naqd.
2. **"Birlashtirish"** — xaritada band stolni bosing: o'sha stol buyurtmasi kassadagi stol buyurtmasiga qo'shiladi,
   o'sha stol bo'shaydi.

Ofitsiant telefoni: bu amallar faqat kassada (pastga qarang).

## Dizayn tanlovi

### Qator / miqdor bo'yicha bo'lish = alohida sotuv
Har qism oddiy sotuv bo'lib o'tadi (o'z `sale_items`, fiskal qatorlari, qoldiq ayirish, `unit_cost` surati, bonus,
xizmat haqi). Shuning uchun qoldiq, fiskal chek va foyda hisobi avvalgi checkout kodidan o'zgarmasdan chiqadi.

- Kassada qism "ajratilgan chek" slotida turadi (`cafe_tables` dagi `Part` bog'lanishi: slot, buyurtma id,
  tanlangan `line_id` + miqdorlar). Bu slot `held_carts` ga yozilmaydi (stol buyurtmasi kabi): dastur qayta ishga
  tushsa ajratilgan chek yo'qoladi, lekin taomlar stolda qoladi — ikki marta sotilmaydi va yo'qolmaydi.
- To'lovda `CafeOrderMeta.open_order_id` + `open_order_take = [{item_index, line_id, qty}]` yuboriladi. `item_index`
  = chekdagi qator tartibi (kombo komponentlari bilan bir xil qoida). Ajratilgan chekka kassir qo'shgan boshqa taom
  oddiy sotuv bo'lib ketadi (stoldan hech narsa olmaydi); miqdor oshirilsa ortig'i ham shunday.
- `insert_order_tx` (sotuv tranzaksiyasi ICHIDA), `open_order_take` bo'sh bo'lmasa: "chekda yo'q taom" tekshiruvi
  o'rniga `cafe::table_split::take_part_tx`:
  - har `line_id` shu ochiq buyurtmaniki, mahsulot / blok sotuv qatori bilan bir xil, miqdor yetarli bo'lishi shart —
    aks holda butun sotuv bekor (rollback, xabar: "Stol buyurtmasi o'zgargan ...").
  - Oshxonaga yuborilgan miqdor **avval to'langan qismga** o'tadi: `sent_taken = min(take, sent)`, qatorda
    `sent - sent_taken` qoladi (≤ qolgan miqdor). Jami yuborilgan miqdor saqlanadi, hech narsa ikki marta
    pishirilmaydi: sotuv cheki (oshxona) faqat `take - sent_taken` ni chiqaradi, stoldagi qoldiq esa o'z
    yuborilmaganini keyingi "Oshxonaga yuborish" da.
  - miqdori 0 bo'lgan qator o'chadi; buyurtmada qator qolmasa `paid` bo'ladi (aks holda `open`).
  - Oshxona ekrani: oldingi bosqich kartochkalari faqat buyurtma butunlay to'langanda to'langan buyurtmaga ko'chadi.
- Variantlar (`+ Pishloq`): oynada taom bilan bitta qator. Taomdan `k / n` olinsa har variant qatoridan
  `round(mod_qty * k / n)` olinadi (`k = n` -> hammasi). Jami saqlanadi (ikki chek yig'indisi = butun hisob).
- Tortiladigan (gramm) va DataMatrix qatorlari bo'linmaydi: faqat hammasi yoki hech narsa.
- Xizmat haqi har qismda shu qism summasidan (o'sha foiz) — proporsional. Yaxlitlash bo'yicha 1 so'mgacha farq
  bo'lishi mumkin (har chek o'z qoidasi bilan hisoblanadi) — hujjatlashtirilgan, xato emas.
- Kombo: qatorning o'z tanlovi (`combo_picks`) bilan ko'chadi. Bonus: ajratilgan chek o'z sloti — o'z mijozini olishi
  mumkin. Yetkazish: stol buyurtmasi doim "Shu yerda", yetkazish ma'lumoti yo'q.

### Teng bo'lish = bitta sotuv, N to'lov ulushi
Bo'linmaydigan taomni (1 plov, 3 mehmon) qator bo'yicha teng bo'lib bo'lmaydi, proporsional "qisman fiskal qator"
esa soliq / qoldiq hisobini buzadi. Shuning uchun "Teng bo'lish" pulni bo'ladi, qatorlarni emas:
- `equal_parts(total, n)`: `total / n` har biriga, qoldiq oxirgisiga (i64, yig'indi = jami).
- Ulushlar holati faqat xotirada (`order_id` + jami bilan). Jami o'zgarsa (telefon taom qo'shdi, chegirma) ulushlar
  tozalanadi va kassir ogohlantiriladi. Dastur qayta ishga tushsa ulushlar yo'qoladi (sotuv hali yozilmagan; olingan
  pul kassada) — kassir qaytadan belgilaydi.
- "Yakunlash" = odatdagi checkout (karta maydoni = karta ulushlari, naqd = qolgani), bitta fiskal chek. Mehmon o'z
  chekini xohlasa — "Alohida chek" (qator bo'yicha) ishlatiladi.

### Birlashtirish va qatorni ko'chirish (`cafe::table_split`)
- `cafe_open_order_merge(from, into)`: ikkalasi `open`, har xil. Kalit = (mahsulot, blok, izoh, DataMatrix kodi,
  kombo tanlovi) — kassa savatidagi bilan bir xil. Qator mavjud qatorga faqat ikkalasi ham "oddiy" bo'lsa qo'shiladi
  (kodsiz, o'zi variant emas, ortidan variant qatorlari kelmaydi); aks holda guruh (taom + variantlari) oxiriga
  qo'shiladi. Yuborilgan miqdor qo'shiladi (≤ miqdor). `from` holati `merged`, `cancel_reason` =
  "Stol X ga birlashtirildi". Oshxona ekrani kartochkalari `into` ga va uning stol nomiga o'tadi.
- `cafe_open_order_move_lines(from, to_table, picks)`: tanlangan `line_id` / miqdor (variantlar yuqoridagi qoida
  bilan) ko'chadi, yuborilgan miqdor avval ko'chgan qismga ("taom yuborilgan bo'lsa u bilan birga ketadi"). Maqsad
  stol bo'sh bo'lsa yangi buyurtma (`dine_in`, manba ofitsianti), band bo'lsa unga qo'shiladi (yuqoridagi kalit
  qoidasi). Manbada qator qolmasa u ham `merged` bo'ladi va kartochkalar maqsadga o'tadi; aks holda kartochkalar
  manbada qoladi (bosqich kartochkasi bo'linmaydi).
- Holat `merged` yangi qiymat: ochiq buyurtmalarni o'qiydigan hamma joy `status = 'open'` bo'yicha filtrlaydi,
  analitika ochiq buyurtmalarni o'qimaydi.
- Kassadagi bog'langan savat: amaldan oldin saqlanadi (`save_now`), keyin bazadan qayta yuklanadi. Bog'langan
  buyurtma yopilgan bo'lsa (birlashtirildi / hammasi ko'chdi / hammasi to'landi) savat tozalanadi va stoldan ajraladi —
  eskirgan savat yangi buyurtma bo'lib qayta ochilmaydi.

## Ofitsiant telefoni
Birlashtirish / ko'chirish / bo'lish faqat kassada. Sabab: telefon API (`/cafe/waiter/*`) faqat qo'shadi (idempotent
`client_request_id`), kassa savati esa bazadagi buyurtmani izi (`lines_fingerprint`) bilan kuzatadi; telefondan
o'chirish / ko'chirish kassa savati bilan to'qnashuv qoidalarini (va pul qabul qilishni) murakkablashtiradi. Telefon
ochiq stollar ro'yxatida birlashgan stolni bo'sh, ko'chgan qatorlarni yangi stolda ko'radi (o'qish o'zgarmagan).

## Sinxron
Ochiq buyurtmalar lokal (sinxron hodisasi yo'q, `open_orders.rs` sarlavhasi). Har qism oddiy sotuv (`sale` hodisasi,
`cafe` bloki bilan) — serverga avvalgidek boradi. `open_order_take` faqat checkout kirishi (`CafeOrderMeta`), sotuv
yozuvi (`CafeOrderRecord`) ga kirmaydi. Backend / mobil o'zgarmaydi.

## Testlar (`cafe/table_split.rs`)
- qator / qisman miqdor bo'yicha to'lov: stoldagi qoldiq, qoldiq ayirish, ikkinchi qism bilan stol bo'shashi;
- eskirgan `take` (miqdor yetmaydi / boshqa buyurtma qatori) — butun sotuv rollback;
- oshxonaga yuborilgan miqdor: avval to'langan qismga, jami saqlanadi, sotuv chekida faqat yuborilmagani;
- `equal_parts` qoldig'i, `group_take` yaxlitlash va jami saqlanishi, xizmat haqi proporsiyasi;
- birlashtirish kalit qoidalari (oddiy qator qo'shiladi, izohli / kodli / variantli alohida), yuborilgan miqdor
  saqlanishi, `merged` holat, manba stol bo'shashi; qatorni band / bo'sh stolga ko'chirish.

## Cheklovlar va xavflar
- Bir vaqtda bitta "Alohida chek" (ikkinchisi oldingisi to'lanmaguncha rad etiladi). Ajratilgan chek faol bo'lganda
  xaritadan stol tanlash rad etiladi (taomlar boshqa stolga yangi buyurtma bo'lib tushmasin).
- Ajratilgan chek ochiq turganda kassir stol chekini o'zgartirsa (taomni o'chirsa) — to'lov tranzaksiyasi rad etadi
  ("Stol buyurtmasi o'zgargan"), kassir ajratilgan chekni tozalab qayta bo'ladi.
- Oshxona ekrani: qisman to'lovda oldingi bosqich kartochkalari ochiq buyurtmada qoladi; qatorni ko'chirishda
  (manba bo'shamasa) kartochka eski stol nomi bilan qoladi.
- "Teng bo'lish" holati xotirada; dastur qayta ishga tushsa ulushlar qaytadan belgilanadi.
- Bog'langan stol savati to'lovdan keyin keyingi taymer tikida (≤250 ms) bazadan qayta quriladi; shu orada saqlash
  urinishi yozmaydi (`save_cart`: buyurtma yopilgan -> hech narsa yozilmaydi, qayta quriladi).
