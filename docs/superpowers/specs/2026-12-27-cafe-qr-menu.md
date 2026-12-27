# V2 kafe — QR menyu (2026-12-27)

Mehmon stoldagi (yoki kassadagi) QR kodni telefon kamerasi bilan skanerlaydi va kafening menyusini ko'radi. Faqat
o'qish: bu bosqichda telefondan buyurtma ham, to'lov ham yo'q. Bozor tadqiqoti: `docs/research/2026-12-26-cafe-pos-market.md`.

## Egasi uchun (UI yo'li)
1. Kassa > "Biznes turi va modullar" (Fast-food / Kafe) > **QR menyu** tugmasini yoqish.
2. Shu oynada "QR MENYU (MEHMON TELEFONIDA)" bloki chiqadi: havola (`https://pos.baribiz.uz/menu/<token>`) va QR rasmi.
3. **SAQLASH** — server menyuni faqat modul saqlangandan (va sinxron bo'lgandan) keyin ko'rsatadi.
4. **QR'ni chop etish** — chek printeridan kichik karta: do'kon nomi, katta QR, "Menyuni ko'rish uchun skanerlang", havola
   matni. Kartani stolga qo'yiladi.
5. **Yangi havola** — token almashadi; eski chop etilgan QR'lar sinxrondan keyin 404 beradi (masalan karta o'g'irlansa yoki
   boshqa joyda tarqalib ketsa).

Menyudagi narx, kategoriya, ko'rinish (Ombor > mahsulot > "4 · KAFE MENYUSI": "Menyuda ko'rsatish") va stop-list kassada
o'zgartiriladi va odatdagi sinxron orqali serverga boradi; sahifa ~1 daqiqada yangilanadi.

## Arxitektura
- **Token** kassada yaratiladi: 32 ta tasodifiy hex belgi (UUID v4 tasodifiyligi, ~122 bit), `settings.cafe_qr_menu`
  (`{"token","title"}`). Sinxron: `cafe_config` turi **`qr_menu`**, key doim `menu`, data `{token, title}` (LWW, boshqa
  cafe_config turlari kabi; ikkinchi kassa shu havolani pull orqali oladi; restore snapshot ham olib keladi). `title` =
  chekdagi do'kon nomi (`settings.store_name`), sozlash oynasi ochilganda o'zgargan bo'lsa yangilanadi.
- **Yoqilganlik** serverda alohida saqlanmaydi: sahifa faqat do'kon profili (`shop_features`, `cafe_features` hodisasi)
  `business_type` fastfood|cafe VA `qr_menu: true` bo'lganda ochiladi. Do'kon rejimiga qaytish yoki modulni o'chirish = 404.
- **Server** (`backend/internal/handlers/qrmenu.go`, `db/qrmenu.go`, `models/qrmenu.go`):
  - `GET /menu/{token}` — HTML (bitta fayl, skriptsiz, tashqi resurssiz, `prefers-color-scheme` bilan yorug'/qorong'i,
    kategoriya chiplari, tabular raqamlar, ~5 KB + menyu). `GET /menu/{token}.json` — xuddi shu menyu JSON.
  - Token -> do'kon: migratsiya `023_qr_menu.sql` — `cafe_config ((data->>'token')) WHERE kind='qr_menu'` UNIQUE indeks.
    Boshqa do'konda bor tokenni push qilish rad etiladi (`rejected_ids`), shuning uchun birov ko'chirib olgan token bilan
    boshqa kafening QR'larini o'z menyusiga burib yubora olmaydi.
  - Menyu qoidalari (kassaning `cafe_menu` bilan bir xil): faol mahsulotlar, `menu_item.is_visible = false` yashirin,
    tartib: kategoriya (katta-kichik harfsiz), `sort_order`, nom. `sale_price <= 0` (xomashyo, bepul variantlar) ko'rinmaydi.
    Kategoriyasiz = "Boshqa". O'lchovli birlik: "90 000 / kg".
  - Stop-list (modul yoqiq bo'lsa): taom o'chirilmaydi, xira va **"Hozir yo'q"** yorlig'i bilan qoladi. Stop faqat o'z
    `stop_day` (Toshkent kuni) da hisoblanadi, egasi "kechasi saqlash" ni yoqgan bo'lsa doim. Avto "xomashyo tugadi" stop
    serverga bormaydi, demak ko'rinmaydi.
  - Qoldiq tugagan taom ham **"Hozir yo'q"**: qoldig'i hisoblanadigan mahsulot (`track_stock = true`, yoki qoldiqsiz qoida
    o'chiq bo'lsa har qanday mahsulot) serverdagi `stock_qty <= 0` bo'lsa. Qoldiqsiz qoida (`models.StocklessEnabled`:
    fast-food / kafe + "Qoldiqsiz taomlar") yoqiq bo'lsa `track_stock = false` taom qoldiqqa qaramay doim mavjud.
    Server qoldig'i hodisalardan (kirim, sotuv, tuzatish) — kassa oflayn sotgan bo'lsa bir oz kechikadi. Son o'zi
    mehmonga chiqmaydi.
  - Kombo (modul yoqiq bo'lsa): tavsif = standart tarkib nomlari ("2× Burger + Kola").
  - Hech qachon chiqmaydi: tannarx, qoldiq soni, ta'minotchi, mahsulot/do'kon id, xodim ismlari.
  - Kesh: `Cache-Control: public, max-age=60`; server har token sahifasini 30 s xotirada saqlaydi (1000 tagacha).
    Keshdan tashqari so'rovlar (noma'lum tokenlar ham) IP bo'yicha daqiqasiga 60 ta, keyin 429.
  - Xavfsizlik sarlavhalari: `Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; ...`,
    `X-Frame-Options: DENY`, `X-Robots-Tag: noindex`. Matn `html/template` bilan escape qilinadi.
  - Noma'lum / almashtirilgan token, modul o'chiq, do'kon rejimi -> 404 sahifa: "Menyu topilmadi. QR kod eskirgan yoki
    menyu o'chirilgan bo'lishi mumkin." JSON'da `{"error","message"}`.
- **Kassa** (`desktop/src/cafe/qr_menu.rs`, `callbacks/cafe_qr_menu.rs`, `ui/cafe/cafe_qr_menu.slint`):
  - `CafeFeatures.qr_menu` (false bo'lsa JSON'ga yozilmaydi — eski payloadlar bayt-bayt bir xil); `qr_menu_on()` = kafe + switch.
  - Server manzili = sync worker'ning `sync_url` (`cloud_base_url_with(db, false)`, yon ta'sirsiz). localhost bo'lsa panelda
    qizil ogohlantirish.
  - QR rasmi KDS manzillari bilan bir xil yo'l (`pairing::render_qr_slint_image`).
  - Chop etish: mavjud mijoz cheki printeri (`printer_name`, `send_raw_to_printer`), ESC/POS native QR (`GS ( k`, model 2,
    xato tuzatish M, qisqa URL uchun 8 nuqtali modul). TSPL rejimidagi printer QR'ni tashlab yuboradi — shuning uchun
    `tspl_receipts_enabled()` bo'lsa chop etish rad etiladi va xabar chiqadi. Kassa qutisi ochilmaydi.
  - Do'kon rejimida panel ko'rinmaydi, token yaratilmaydi, hech narsa navbatga qo'yilmaydi.

## Testlar
- Go: `models/qrmenu_test.go` (token, yoqilganlik, cafe_config validatsiyasi, menyu qurish: yashirin / narxsiz / faol emas,
  tartib, stop kuni va "kechasi saqlash", kombo tavsifi, sarlavha zaxirasi), `handlers/qrmenu_test.go` (HTML va JSON, kesh
  va CSP sarlavhalari, tannarx/qoldiq/id sizmasligi, HTML escape, o'chiq / noma'lum / almashtirilgan token, do'kon rejimi,
  noto'g'ri sozlama rad etilishi, 429), `db/qrmenu_pg_test.go` (PostgreSQL: boshqa do'kon tokeni rad etiladi, qidiruv).
- Rust: `cafe/qr_menu.rs` (token, ensure/rotate va outbox, pull qo'llash, config_sync orqali, features JSON inert),
  `hardware/printer.rs` (QR karta baytlari), `callbacks/cafe_qr_menu.rs` (server ogohlantirishi, QR rasmi).

## Keyingi bosqich
Stol QR kartasi va ofitsiantni chaqirish / hisob so'rash: `2026-12-27-cafe-qr-call.md` (u yerda token poygasi tuzatishi ham:
`rotated_at`, oyna ochilganda token yaratilmaydi). Qilinmagan: telefondan buyurtma, rasm, til tanlash, menyuni oflayn LAN
orqali berish.
