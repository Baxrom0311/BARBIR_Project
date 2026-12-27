# V2 kafe — stol QR kartasi va "Ofitsiantni chaqirish" / "Hisobni so'rash" (2026-12-27)

QR menyu (`2026-12-27-cafe-qr-menu.md`) ustiga: har stolga alohida QR karta. Mehmon skanerlaganda sahifada
**"Stol: 5"** ko'rinadi va (modul yoqiq bo'lsa) ikkita katta tugma: **"Ofitsiantni chaqirish"** va **"Hisobni so'rash"**.
Chaqiruv kassada (o'ng yuqorida kichik karta + ovoz) va ofitsiant telefonida (stollar ekrani tepasida) chiqadi; "OK"
hamma joyda yopadi. Telefondan buyurtma / to'lov hali yo'q.

## Egasi uchun (UI yo'li)
1. Kassa > "Biznes turi va modullar" (Fast-food / Kafe) > **QR menyu** yoqilgan bo'lsin (QR menyu spetsifikatsiyasi).
2. Shu ro'yxatda **"QR: ofitsiantni chaqirish"** ni yoqing (QR menyuni ham avtomatik yoqadi; QR menyu o'chsa bu ham
   o'chadi) > **SAQLASH**.
3. "QR MENYU" blokidagi **"STOL QR KARTALARI"**: stol nomiga bosing — shu stolning kartasi chek printeridan chiqadi;
   **"Hammasini chop etish (N ta)"** — barcha faol stollar bitta ishda (har karta o'z kesimi bilan). Karta: do'kon nomi,
   katta "STOL 5", QR, "Menyu va ofitsiantni chaqirish uchun skanerlang". Stollar "Stollar va zal" modulida qo'shiladi.
4. Chaqiruv kelganda kassada: "Stol 5: ofitsiant chaqirilmoqda" / "Stol 5: hisob so'ralmoqda" (sariq), "2 daq oldin",
   **OK**. Bir vaqtda 3 ta karta, qolgani "Yana N ta chaqiruv". Ekran to'silmaydi, savdo davom etadi.
5. Ofitsiant telefoni (Ofitsiant bo'limi, stollar ekrani): tepada xuddi shu kartalar va **OK**.
6. **"Yangi havola"** tokenni almashtiradi: umumiy QR ham, BARCHA stol kartalari ham eskiradi — qaytadan chop eting.

## Arxitektura
- **Stol ref** (`?t=`): `sha256("qrt1:" + token + ":" + table_id)` ning birinchi 10 hex belgisi. Hech qayerda saqlanmaydi
  va sinxron qilinmaydi: kassa (`cafe/qr_call.rs::table_ref`) va server (`models.QRTableRef`) bir xil hisoblaydi (golden
  test ikkala tomonda: `"6aff9a5f93"`). Stol id (UUID v7) kassa / ofitsiant telefonidan tashqariga chiqmaydi, demak
  ref'ni topish = 40 bit taxmin (+ IP limiti). Token almashsa barcha ref'lar almashadi. O'chirilgan (`is_active: false`)
  stolning ref'i ishlamaydi.
- **Sahifa** `GET /menu/{token}?t={ref}`: faol stol topilsa sarlavha ostida "Stol: <nom>" (JSON'da `table`), `qr_call`
  yoqiq bo'lsa oddiy HTML forma (JS yo'q, `POST {token}/call`, `t`, `kind=waiter|bill`; JSON'da `calls: true`).
  Noma'lum ref — oddiy menyu (xato emas). Kesh kaliti ref'ni o'z ichiga oladi. CSP `form-action 'self'`.
- **Chaqiruv** `POST /menu/{token}/call` (`handlers/qrcall.go`): faqat jonli token + `qr_menu` VA `qr_call` yoqiq kafe +
  faol stol ref'i; aks holda 404 sahifa. Yangi chaqiruv `qr_calls` jadvaliga (migratsiya `024_qr_calls.sql`: id, shop,
  table_ref, table_label, kind, created_at, acked_at, created_ip — IP faqat suiiste'mol tekshiruvi uchun, hech qachon
  qaytarilmaydi). Shu stol + tur bo'yicha 60 s ichida yoki hali jonli chaqiruv bo'lsa yangisi yozilmaydi — mehmon baribir
  "Chaqiruv allaqachon yuborilgan" tasdiqini ko'radi. Do'konda 200 tadan ko'p jonli chaqiruv bo'lmaydi. Bir IP'dan 10
  daqiqada 20 ta POST (429). PostgreSQL'da do'kon bo'yicha advisory lock (ikki bir vaqtdagi bosish = bitta chaqiruv), 48
  soatdan eski qatorlar keyingi chaqiruvda o'chiriladi. JSON do'kon (bitta do'kon) chaqiruvlarni faqat xotirada saqlaydi.
  Tasdiq sahifasi: "Chaqiruv yuborildi", "Stol: 5", "Menyuga qaytish" havolasi. `Cache-Control: no-store`.
- **Jonli** = acked emas va 15 daqiqadan yosh. `GET /api/v1/cafe/calls` (auth, do'kon bo'yicha) va
  `POST /api/v1/cafe/calls/ack {"ids"}` (idempotent, begona id'lar e'tiborsiz). OpenAPI yangilangan.
- **Kassa** (`cafe/qr_call.rs`): xotiradagi `CallBoard` (SQLite / outbox yo'q). Sync worker har siklda (heartbeat'dan
  keyin) `maybe_poll`: modul o'chiq bo'lsa taxtani tozalab hech narsa yubormaydi; yoqiq bo'lsa ~10 s da avval kutayotgan
  ack'larni yuboradi (xato bo'lsa qaytadan navbatga), keyin ro'yxatni oladi. Server ro'yxati — haqiqat (boshqa kassa
  yopgan chaqiruv shu yerda ham yo'qoladi); "OK" bosilgan chaqiruv ack yetib borguncha yashirin qoladi. Muddati server
  vaqti bo'yicha hisoblanadi (`server_time`), kassa soati noto'g'ri bo'lsa ham 15 daqiqada o'chadi; oflaynda mahalliy
  muddat bilan o'chadi. Yangi chaqiruvda bir marta Windows `MessageBeep` (boshqa OT'da jim).
- **UI**: `ui/cafe/cafe_qr_call.slint` (`CafeQrCall`, `QrCallBanner`, main.slint'da o'ng yuqorida, toast ko'rinsa pastroqda),
  `callbacks/cafe_qr_call.rs` (250 ms taymer: faqat taxta o'zgarganda yoki 15 s da qayta chizadi). Stol kartalari:
  `CafeQrMenu.tables`, `print-table`, `print-all-tables` (`callbacks/cafe_qr_menu.rs`),
  `hardware/printer.rs::build_qr_table_card_escpos` (ESC/POS; TSPL rejimida rad etiladi, kassa qutisi ochilmaydi).
- **Ofitsiant telefoni API** (`sync/local_http/cafe_calls.rs`, ofitsiant API darvozasi ortida: kafe + tables + waiter_app):
  `GET /api/v1/cafe/calls` -> `{"enabled", "calls": [{id, table_id, table_label, kind, text, created_at}]}` (ref emas,
  mahalliy `table_id`), `POST /api/v1/cafe/calls/{id}/dismiss` -> `{"ok": true}` / 404. Flutter: `models/guest_call.dart`,
  `WaiterApi.fetchCalls/dismissCall`, `WaiterController.calls` (stollar bilan birga ~5 s da yangilanadi; eski kassa = 404 =
  jim), `GuestCallBanner` stollar ekrani tepasida.
- **Inert**: `CafeFeatures.qr_call` false bo'lsa JSON'ga yozilmaydi (eski payloadlar bayt-bayt bir xil); `qr_call_on()` =
  kafe + `qr_menu` + `qr_call`. Do'kon rejimida panel yo'q, worker hech narsa so'ramaydi, taxta bo'sh, banner chizilmaydi.

## QR token poygasi (review tuzatishi, shu branchda)
Ikki kassa bir-birining tokenini bosib ketmasligi uchun: token faqat modul yoqilganda yoki "Yangi havola" da yaratiladi
(sozlash oynasi ochilganda HECH QACHON — `cafe_qr_menu_refresh_title` faqat sarlavhani yangilaydi); `qr_menu` data'sida
`rotated_at`; server (`models.MergeQRMenu`, `db/qrmenu_rotation.go`) va kassa (`qr_menu::apply_remote_qr_menu`) eng yangi
`rotated_at` li tokenni saqlaydi (event `updated_at` idan qat'i nazar), sarlavha esa LWW. Stol ref'lari tokendan
hosil bo'lgani uchun shu qoidaga avtomatik bo'ysunadi.

## Ommaviy marshrutlar limiti (review tuzatishi)
`/menu` keshdan tashqari so'rovlari va chaqiruv POST'i yangi `publicLimiter` (`handlers/publiclimit.go`) dan foydalanadi:
IP boshiga bitta qat'iy oyna hisoblagichi, eskilarini oynada bir marta tozalash, 20 000 IP chegarasi; to'lganda yangi IP
rad etiladi (bazani himoya qiladi). Litsenziya limiteri o'zgarmagan.

## Testlar
- Go: `models/qrcall_test.go` (ref golden / shakl / token bog'liqligi, yoqilganlik, faol stol, 60 s / jonli / chegara,
  id tozalash), `models/qrmenu_rotation_test.go`, `handlers/qrcall_test.go` (stol sahifasi va JSON, qr_call o'chiq,
  oqim: chaqiruv -> takror -> hisob -> ro'yxat -> ack -> cooldown, noto'g'ri kirishlar, auth, IP limiti, eski kassa
  rotatsiyani bekor qila olmasligi), `handlers/publiclimit_test.go`, `db/qrcall_pg_test.go` (PostgreSQL, ixtiyoriy).
- Rust: `cafe/qr_call.rs` (ref golden, matnlar, taxta: yangi/ack/eskirish/tozalash, features JSON inert),
  `callbacks/cafe_qr_call.rs` (yosh matni, 3 karta + hisoblagich), `hardware/printer.rs` (stol kartasi baytlari),
  `cafe/qr_menu.rs` (oyna ochilganda token yaratilmaydi, rotatsiya birlashuvi), `sync/local_http/tests.rs` (telefon API).
- Dart: `test/guest_call_test.dart` (model, controller ro'yxat / 404 / tarmoq xatosi / OK, banner vidjeti).

## Qilinmagan / xavflar
- Chaqiruvlar faqat internet orqali (bulut). Internet yo'q bo'lsa mehmon sahifasi ham ochilmaydi.
- Ovoz faqat Windows tizim ovozi; ofitsiant telefonida ovoz / push yo'q (stollar ekrani ochiq bo'lganda ~5 s da ko'rinadi).
- Kassa va telefon kechikishi: server -> kassa ~10-16 s, kassa -> telefon ~5 s.
- Stol kartasini suratga olgan odam stol yonida bo'lmasa ham chaqira oladi (60 s / stol / tur va IP limiti bilan cheklangan).
