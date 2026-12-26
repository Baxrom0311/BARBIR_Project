# Bari Biz! — Versiyalar Tarixi (Changelog)

Har bir yangi build chiqarilganda versiya raqami `desktop/Cargo.toml`, `installer/BariBiz.iss` va ilova ichidagi versiya nishonchasida avtomatik yangilanadi.

---

## v1.1.0 (POS) — Yangilash xavfsizligi va versiya belgisi
- Yangilash: Ed25519 imzo tekshiruvi (ochiq kalit `UPDATE_PUBKEY` kiritilgandagina majburiy), yangilashdan oldin baza zaxirasi, oldingi versiya `BariBiz_prev.exe` sifatida saqlanadi, yangi versiya qayta-qayta to'xtasa avtomatik qaytarish.
- Versiya `v1.1.0 (git-sha)` ko'rinishida ko'rsatiladi va `X-App-Version` sarlavhasida yuboriladi. Reliz tartibi: `docs/RELEASING.md`.

---

## v1.0.12 (POS) & v1.1.1 (Android) — Xavfsizlik, Litsenziya, Chek sozlamalari va Full-Stack Audit (2026-11-30)
**Installer:** `dist/BariBiz_Setup_v1.0.12.exe` | **POS:** `dist/BariBiz_POS/BariBiz.exe` | **Mobile APK:** `dist/BariBiz_Mobile_v1.1.1.apk`

### Full-Stack Audit va Sinxronizatsiya Tuzatishlari
- **Kompyuter va telefon soati farqida sinxronizatsiya uzilmasligi (`local_http/mod.rs`, `mobile_events.rs`):** Endi telefondan yuborilgan mahsulot tahriri/o'chirishi POS serverining aniq vaqti bilan muhrlanadi — telefon soati orqada qolgan bo'lsa ham o'zgarishlar hech qachon jim tashlab ketilmaydi (va jonli ombor qoldig'i ustidan yozilmaydi).
- **Mobil Blok Kirim aniq hisobi (`mobile_events.rs`):** `pack_cost` to'liq qabul qilinib, `2 blok × 50 000 = 100 000 so'm` (`pack_qty = 6`) kabi kirimlarda 1 so'mlik yaxlitlash tufayli kirimning jim tushib qolishi 100% bartaraf etildi.
- **O'chirilgan shtrix-kod himoyasi (`resolve_product_id`):** Faqat `is_active = 1` mahsulot qaytariladi; qayta yaratilgan shtrix-kod eski o'chirilgan qatorga yopishib qolmaydi.
- **Manfiy qoldiq va panika himoyasi (`db/products.rs`, `db/analytics.rs`):** Sinxronizatsiyadan kelgan `stock_qty` `max(0)` bilan cheklanadi, `analytics.rs` dagi oxirgi `.expect(...)` xavfsiz `Option` zanjiriga almashtirildi.
- **Kassa savati jonli yangilanishi (`timers.rs`):** Mobil yoki serverdan narx/qoldiq yangilanganda Kassa ochiq savatlari (`Chek #1`, `Chek #2`) darhol qayta hisoblanadi.
- **Mobil yangi mahsulot formasi (`product_form_sheet.dart`):** Yangi tovar qo'shishda va `SAQLASH + YANA` dan keyin narx/qoldiq kataklari `'0'` bilan to'lib qolmaydi — darhol toza yoziladi.

### Litsenziya (15 kunlik sinov + pullik kalit)
- Sinov muddati serverda qurilma fingerprinti bo'yicha saqlanadi: qayta o'rnatish yoki bazani o'chirish yangi sinov bermaydi.
- Ed25519 imzolangan token, offline tekshiruv; qurilmaga bog'langan; soatni orqaga surishdan himoya (baza + `license.dat`).
- Sinov/litsenziya tugagach yangi savdo bloklanadi, hisobotlar va ma'lumotlar ochiq qoladi.
- Backend: `/api/v1/license/{trial,activate,refresh}`, admin API, Telegram `/litsenziya`, `LICENSE_ENFORCE_SYNC`.
- Mobil ilova POS litsenziya tokenini oladi va bulutga yuboradi.

### Chek sozlamalari
- Sozlamalarda qog'oz kengligi (58/80 mm), nusxa soni, kesish, oxirgi qator, manzil va "Test chek".
- O'rnatuvchiga ixtiyoriy Xprinter haydovchisi (`installer/drivers/XprinterDriver.exe`).

- **Tokenlar/parollar:** har o'rnatishda tasodifiy `sync_token` va 8 xonali aktivatsiya kodi (`activation_code.txt`); `baribr-dev-token`, `baribiz2026`, PIN `1234` olib tashlandi. Server kuchsiz `SYNC_TOKEN` bilan ishga tushmaydi.
- **Wi-Fi:** UDP discovery tokenni yubormaydi; lokal serverda token doimiy-vaqtli tekshiriladi, urinish chegarasi, ulanish limiti, CORS yo'q; firewall faqat `private` tarmoqda.
- **PIN:** 5 xatodan keyin 30 soniya qulf; Vozvrat faqat Ombor PIN bilan; kassir katalogida tannarx/marja bo'sh.
- **Sync:** buzuq hodisa navbatni to'smaydi (`failed` holati, `rejected_ids`); mobil kirim/spisaniye xatolari jim yutilmaydi; zaxira inventarizatsiya va mobil katalog tahriri bilan ustidan yozilmaydi.
- **OTA:** SHA-256 majburiy, yuklash manzili sync server bilan bir host.
- **Markirovka:** markirovkali tovar DataMatrix kodisiz sotilmaydi (`enforce_marking` sozlamasi, standart: yoqilgan).
- **Mobil:** token/PIN keystore'da; QR ulanishda tasdiq oynasi; internet uchun faqat https.

---

## v1.0.11 (2026-11-28)
**Installer:** `dist/BariBiz_Setup_v1.0.11.exe` | **POS:** `dist/BariBiz_POS/BariBiz.exe` | **Mobile APK:** `dist/BariBiz_Mobile_v1.1.0.apk`

- **Ta'minotchilar uchun sensorli O'zbekcha Kalendar (`CalendarModal`):**
  - Endi **Muddat / Deadline** maydoniga qo'lda `KK.OO.YYYY` yozish shart emas — bosilganda chiroyli sensorli **Kalendar oynasi** ochiladi (`Yangi ta'minotchi` va `Tanlangan ta'minotchi` ikkalasida ham!).
  - Oylar bo'yicha `◀ / ▶` o'tish, 1 bosishda tezkor tugmalar (**`Bugun` | `+3 kun` | `+7 kun` | `+14 kun` | `+30 kun`**), bugungi kun yashil va tanlangan kun olovrang belgisi, hamda **`Tozalash`** tugmasi qo'shildi.

---

## v1.1.0 — Android Mobil (`BariBiz_Mobile_v1.1.0.apk`, 2026-11-28)
**Mobile APK:** `dist/BariBiz_Mobile_v1.1.0.apk` | **POS:** `dist/BariBiz_Setup_v1.0.10.exe`

- **Android ilova faqat Mahsulot qo'shish, Kirim va POS Ombor sinxronizatsiyasi uchun optimallashtirildi:**
  - Keraksiz `Nazorat (Dashboard)` va `Inventarizatsiya` bo'limlari hamda 2 000+ qator ortiqcha kod va 3 ta ortiqcha HTTP so'rov olib tashlandi — ilova yengil, tezkor va kam trafik sarflaydigan qilindi.
  - **Yangi 2-tab + Markaziy `SKANER` navigatsiyasi (`AppShell`):**
    - Chapda **`Ombor`** (jonli POS ombori, qidiruv, filtrlar, `+ Yangi`, `+ Kirim`, harakatlar tarixi);
    - Markazda yirik **`SKANER`** tugmasi (1 bosishda kamera ochiladi: mavjud shtrix-kod -> darhol **Kirim**, yangi shtrix-kod -> darhol **Yangi mahsulot qo'shish**);
    - O'ngda **`POS Ulash`** (1 bosishda QR ulash, Wi-Fi'dan POS avto-topish, sinxronizatsiya holati).
  - **POS bilan 100% bir xil validatsiya va aniq Blok Kirim hisobi:**
    - `2 blok × 50 000 = 100 000 so'm` 1 so'mgacha aniq hisoblanadi; `To'liq to'landi` / `Qarzga (0)` tezkor tugmalari va jonli qarz ko'rsatkichi qo'shildi.
    - Sotish narxi kelish narxidan kam bo'lmasligi, to'lov kirim summasidan oshmasligi, spisaniye qoldiqdan oshmasligi va O'zbekiston telefon operator kodi tekshiruvi POS bilan 100% moslandi; avto-sinxronizatsiya har **4 soniyada** ishlaydi.

---

## v1.0.10 (2026-11-28)
**Installer:** `dist/BariBiz_Setup_v1.0.10.exe` | **POS:** `dist/BariBiz_POS/BariBiz.exe` | **Mobile APK:** `dist/BariBiz_Mobile_v1.0.4.apk`

- **Yagona qat'iy 9 raqamli `UzPhoneInput` komponenti (barcha 5 ta telefon maydonida) va 4 raqamli PIN cheklovi:**
  - `FocusScope.capture-key-pressed` orqali **10-raqam va harflar `TextInput` ga yetib bormasidan oldin bloklanadi** — kursor hech qachon sakramaydi, orqaga qaytmaydi va `901234567` dan 1 ta ham ortiq raqam yozib bo'lmaydi!
  - O'ng tomonda jonli **`5/9` → `✓` (yashil)** yoki noto'g'ri operator kodi uchun **`!` (qizil)** indikatori qo'shildi.
  - Barcha 5 joyda (`Ta'minotchilar`, `Nasiyalar`, `Kassa -> Nasiya`, `Login`, `Sozlamalar`) bir xil `+998 | 901234567 ✓` komponenti ishlaydi; Sozlamalardagi Ombor PIN ham qat'iy **4 raqamda** to'xtaydi.

---

## v1.0.9 (2026-11-28)
**Installer:** `dist/BariBiz_Setup_v1.0.9.exe` | **POS:** `dist/BariBiz_POS/BariBiz.exe` | **Mobile APK:** `dist/BariBiz_Mobile_v1.0.4.apk`

- **`1024×768` monoblokda Windows Taskbar pastki qismni bosib qolishi 100% tuzatildi:**
  - `MainWindow` ning `min-height: 768px` cheklovi `680px` ga tushirildi va dastur ochilganda oyna aniq Windows `rcWork` (Taskbar tepasigacha — `1024×728`) o'lchamiga joylashadi (`enforce_frameless_window_for_current_app(false)`).
  - Endi Login oynasi pastki qismi (`v1.0.9`), Sidebar, Kassa va Ombor tugmalari Windows panelining tagiga kirib qolmaydi — barcha 4 tomoni aniq ko'rinadi.

---

## v1.0.8 (2026-11-28)
**Installer:** `dist/BariBiz_Setup_v1.0.8.exe` | **POS:** `dist/BariBiz_POS/BariBiz.exe` | **Mobile APK:** `dist/BariBiz_Mobile_v1.0.4.apk`

- **Slint `TextInput` kursor sakrashi va raqamlar orqada qolib ketishi (ildiz sababi) 100% bartaraf etildi:**
  - `edited =>` ichidan `TextInput.text` ni Rust orqali qayta yozish (`on_format_phone_field` probel qo'shishi va `cash/discount` qayta yozishi) Slint 1.9 da `cursor_position` ni eski bayt indeksida qoldirib, keyingi bosilgan raqamlarni orqaga surib qo'yayotgan edi.
  - Barcha `TextInput` maydonlaridan jonli matnni qayta yozish (live text mutation) butunlay olib tashlandi — Slint ning o'z `InputType.number` klaviatura filtri harflarni kursorni siljitmasdan bloklaydi, saqlashda esa `validation::validate_uz_phone` 9 ta raqam, O'zbekiston operator kodi va `+998 XX XXX XX XX` formatini qat'iy tekshirib bazaga chiroyli yozadi.

---

## v1.0.7 (2026-11-28)
**Installer:** `dist/BariBiz_Setup_v1.0.7.exe` | **POS:** `dist/BariBiz_POS/BariBiz.exe` | **Mobile APK:** `dist/BariBiz_Mobile_v1.0.4.apk`

- **To'liq biznes-mantiq, buxgalteriya va kassa-ombor auditi (8 ta chuqur xato tuzatildi):**
  - **Z-Hisobot yangi smenasi `0 so'm` dan ochiladi:** Kecha yopilgan Z-Hisobotdagi kassa naqd puli keyingi kunning boshlang'ich qoldig'iga o'tib ketishi (`opening_cash`) tuzatildi.
  - **Qisman to'langan Nasiya chekini Vozvrat qilish:** Mijoz qarzining faqat qolgan qismi yopiladi, avval naqd to'lagan qismi esa kassa qutisidan (`expected_cash`) to'g'ri ayiriladi.
  - **Analitika TOP-5 da Vozvrat (qaytarish) hisobga olinadi:** Qaytarilgan tovarlar endi TOP-5 reytingini sun'iy oshirmaydi — faqat sof sotuv ko'rsatiladi.
  - **Blok kirimida 1 so'mlik yaxlitlash xatosi tuzatildi:** Masalan `6 talik blok × 50 000 so'm = 100 000 so'm` (avval `99 996` bo'lib qolardi) — ham preview, ham SQLite da 1 so'mgacha aniq hisoblanadi.
  - **Kassadagi `Chek #1` va `Chek #2` jonli Ombor bilan sinxronlandi (`sync_carts_with_live_db`):** Omborda narx o'zgarsa, spisaniye qilinsa yoki `Chek #1` sotib yuborsa, `Chek #2` va Kassa savati darhol yangi narx va mavjud qoldiqqa moslashadi.
  - **Tovar tahrirlashda blok narxi himoyasi:** Blok narxi qo'lda berilmagan tovarning dona narxi oshirilganda eski blok narxi saqlanib qolishi oldi olindi; blok narxi blok kelish narxidan kam bo'lishi taqiqlandi.
  - **Touch-ekran qulayligi va navigatsiya:** Barcha `+998` telefon maydonlarining istalgan joyiga bosilganda kursor darhol tushadi; `Nasiyalar` tabiga o'tilganda va Vozvratdan keyin barcha ro'yxatlar/analitika darhol yangilanadi; qidiruvdagi so'zlar (`"cola"`) yangi mahsulot shtrix-kodiga tushib qolmaydi.

---

## v1.0.6 (2026-11-28)
**Installer:** `dist/BariBiz_Setup_v1.0.6.exe` | **POS:** `dist/BariBiz_POS/BariBiz.exe` | **Mobile APK:** `dist/BariBiz_Mobile_v1.0.4.apk`

- **Barcha maydonlarda Senior darajadagi qat'iy validatsiya (`desktop/src/validation.rs`):**
  - **O'zbekiston telefon raqami validatsiyasi va jonli maskasi (`+998 XX XXX XX XX`):**
    - Barcha 5 ta telefon maydonida (**Ta'minotchilar, Nasiya mijozlar, Kassa Nasiya, Login, Tizim Sozlamalari**) harf va ortiqcha raqam kiritish jonli bloklanadi, raqam avtomatik `90 123 45 67` ko'rinishida formatlanadi.
    - Saqlashda aynan **9 ta mahalliy raqam**, rasmiy O'zbekiston operator/hudud kodi (`90, 91, 93, 94, 95, 97, 98, 99, 88, 77, 70, 55, 50, 33, 20, 71...`), soxta `000 00 00` raqamlar va dublikat raqamlar qat'iy tekshiriladi.
  - **Xatolikda forma tozalanmaydi:** Ta'minotchilar, Nasiya va Spisaniye formalarida validatsiya xatosi chiqsa yozilgan ma'lumotlar saqlanib qoladi — faqat muvaffaqiyatli saqlangandagina tozalanadi.
  - **Barcha moliyaviy va son maydonlarida qat'iy tekshiruv:**
    - **Mahsulot qo'shish/tahrirlash:** sotish narxi `> 0`, sotish narxi kelish narxidan kam bo'lmasligi, manfiy qoldiq taqiqlanishi, shtrix-kod formati va blok shtrix-kodi bilan to'qnashmasligi.
    - **Kirim:** to'langan summa jami kirim qiymatidan oshmasligi, faol tovar tekshiruvi.
    - **Chiqim / Spisaniye:** ombordagi mavjud qoldiqdan ortiq spisaniye qilish bloklandi.
    - **Kassa / Nasiya:** chegirma jami summadan oshmasligi, naqd to'lov yetarliligi, nasiya to'lovi qarzdan oshmasligi, jonli raqam filtri.
    - **Sozlamalar:** do'kon nomi, egasi ismi, `+998` telefoni, aynan 4 raqamli PIN va `http(s)://` server URL qat'iy tekshiriladi.
    - **Ogohlantirish banneri (Toast):** kengaytirilgan va ko'p qatorli (`word-wrap`) — barcha xabarlar kesilmasdan to'liq o'qiladi.

---

## v1.0.5 (2026-11-28)
**Installer:** `dist/BariBiz_Setup_v1.0.5.exe` | **POS:** `dist/BariBiz_POS/BariBiz.exe` | **Mobile APK:** `dist/BariBiz_Mobile_v1.0.4.apk`

- **Ombor qoldig'idan ortiq sotishni 100% qat'iy bloklash (Kassa ↔ Ombor to'liq sinxron):**
  - **Skaner / Tez qo'shish / Katalog:** Ombordagi jonli qoldiq (`stock_qty`) SQLite bazadan tekshiriladi — qoldiq `0` bo'lsa yoki savatdagi jami dona soni ombordagi qoldiqdan oshsa qo'shilmaydi va aniq o'zbekcha qizil ogohlantirish chiqadi.
  - **`+` tugmasi va `Dona / Blok` almashtirish:** `+` bosilganda yoki `Dona -> Blok` ga o'tkazilganda jami dona soni (`blok_soni × blokdagi_dona`) ombor qoldig'i bilan solishtiriladi — masalan, omborda `15 dona` bo'lsa `16` yoki `60 dona` (10 blok) urib bo'lmaydi.
  - **SQLite `complete_sale` atomik tranzaksiyasi:** Savatdagi bir xil tovarning barcha qatorlari (ham `dona`, ham `blok` qatorlari) jamlanib, bazadagi jonli `stock_qty` bilan qayta tekshiriladi — minusga o'tish (`stock < 0`) texnik jihatdan imkonsiz qilindi.

---

## v1.0.4 (2026-11-28)
**Installer:** `dist/BariBiz_Setup_v1.0.4.exe` | **POS:** `dist/BariBiz_POS/BariBiz.exe` | **Mobile APK:** `dist/BariBiz_Mobile_v1.0.4.apk`

- **Mobil ilova (`v1.0.4`) — sinxronizatsiya va 2 500+ qator musr kod tozalandi:**
  - `http.Client` soket sizib chiqishi bartaraf etildi (bitta doimiy ulanish ishlatiladi); sinxronizatsiya 50 talik xavfsiz paketlarga bo'lindi va telefon ilovaga qaytganda (`resumed`) darhol sinxronlanadi.
  - **Wi-Fi Avto-topish (UDP)** endi barcha Samsung/Xiaomi/Redmi va routerlarda ishlashi uchun ham `255.255.255.255`, ham faol Wi-Fi `/24` tarmog'iga (`192.168.x.255`) 3 marta signal yuboradi.
  - POS ichki serveridagi (`local_http.rs`) mijozlar qarzi hisobi jonli `customers` jadvaliga ulandi (to'langan nasiyalar mobilda ham darhol ayiriladi).
  - Mobil ilovadagi 2 500+ qator keraksiz eski Flutter-Desktop kodlari (`kassa/`, `pin_dialog.dart`, `pos_models.dart`, `qr_flutter`, `_demoSeedProducts`) butunlay olib tashlandi.
- **SQLite bazani to'liq mustahkamlash va tezlashtirish:**
  - 8 ta yangi ishlab chiqarish indeksi qo'shildi (`products`, `sales`, `shifts`, `suppliers`, `customers`, `customer_debt_txs`, `stock_intakes`) — qidiruv, oflayn analitika, nasiya va Z-Hisobot arxivi o'n minglab cheklarda ham millisekundlarda ishlaydi.
  - WAL fayli chegarasi (`PRAGMA journal_size_limit = 16MB`) va `auto_vacuum = INCREMENTAL` yoqildi — monoblok 24/7 ishlaganda ham baza shishib ketmaydi.
  - Ilova ishga tushganda avtomatik **FTS5 o'z-o'zini tiklash (`ensure_fts5_healthy`)**, 30 kundan eski sinxronlangan navbatlarni tozalash (`prune_synced_queues`) va Z-Hisobot/Zaxirada avtomatik **`maintenance_optimize()`** (`wal_checkpoint + incremental_vacuum + optimize`) qo'shildi.
  - **Aniq o'zbekcha himoya tekshiruvlari:** bir xil shtrix-kod / blok shtrix-kod, dublikat ta'minotchi va dublikat mijoz kiritilishining oldi olindi; o'chirilgan tovarni kassada sotib yuborish bloklandi.
- **0 ta musr kod / 0 ta `#[allow(dead_code)]`:**
  - `desktop/src/` bo'ylab barcha ortiqcha maydonlar, foydalanilmaydigan `#[allow(dead_code)]` belgilari va `.unwrap()` qoldiqlari to'liq olib tashlandi (**15/15** birlik testlari muvaffaqiyatli).

---

## v1.0.3 (2026-11-28)
**Installer:** `dist/BariBiz_Setup_v1.0.3.exe` | **POS:** `dist/BariBiz_POS/BariBiz.exe`

- **Analitika — 100% Oflayn Kunlik, Haftalik, Oylik va Barchasi (Shu paytgacha) hisobotlari:**
  - `Ombor -> Analitika` tepasida **4 ta davr tugmasi** qo'shildi: **`Bugun`** | **`Haftalik (7 kun)`** | **`Oylik`** | **`Barchasi (Jami)`** — barchasi to'g'ridan-to'g'ri lokal SQLite bazadan internet bo'lmasa ham 100% oflayn hisoblanadi.
  - Har bir davr bo'yicha **Tushum, Sof foyda, Cheklar soni, Naqd / Karta / Nasiya kesimi**, **dinamik grafik** va **TOP-5 tovarlar** ko'rsatiladi.
  - **SHU PAYTGACHA JAMI** (barcha davr tushumi, sof foydasi va cheklar soni) va **Oylik hisobotlar arxivi (barcha oylar bo'yicha)** qo'shildi.

---

## v1.0.2 (2026-11-28)
**Installer:** `dist/BariBiz_Setup_v1.0.2.exe` | **POS:** `dist/BariBiz_POS/BariBiz.exe`

- **Sof to'liq ekran Monoblock Kiosk rejimi (`—`, `□`, `×` olib tashlandi):**
  - Tepadagi `Topbar` va `Login` oynalaridan barcha oyna tugmalari (`—`, `□`, `×`) butunlay olib tashlandi — kassir bilmasdan dasturni yopib yoki kichraytirib yubora olmaydi, tepada ham ko'proq joy ochildi.
  - Ilova ishga tushganda darhol to'liq ekran Monoblock kiosk rejimida ochiladi (`rcMonitor`).
  - Do'kon egasi uchun PIN-kod bilan himoyalangan **`Ombor -> Hisobotlar / Sozlamalar`** ichida **`DASTURNI YOPISH`** tugmasi qo'shildi.

---

## v1.0.1 (2026-11-28)
**Installer:** `dist/BariBiz_Setup_v1.0.1.exe` | **POS:** `dist/BariBiz_POS/BariBiz.exe`

- **Kassa -> Nasiya (F.I.Sh. + `+998` telefon) va alohida `Nasiyalar` bo'limi:**
  - Kassada `Nasiya` tanlanganda mijoz F.I.Sh., `+998` telefon raqami va avvalgi qarzdorlarni 1 bosishda tanlash qo'shildi.
  - Kassa chap menyusida alohida **`Nasiyalar`** bo'limi qo'shildi: umumiy qarz KPIlari, ism/telefon qidiruvi, `To'liq yopish` yoki qisman to'lov (`Naqd` / `Karta`), kassa naqd qutisi bilan avtomatik bog'lanish va to'liq nasiya tarixi.
  - Nasiyaga sotilgan chek `Vozvrat` qilinsa mijoz qarzi ham avtomatik ayiriladi.
- **X-Hisobot va Z-Hisobot — 80mm chek ko'rinishi, printerdan chop etish va Arxiv:**
  - `X-Hisobot` va `Z-Hisobot` bosilganda ekranda darhol **80mm chek ko'rinishidagi modal** ochiladi va bir vaqtning o'zida haqiqiy **Xprinter**ga ESC/POS chop etishga yuboriladi.
  - **Yopilgan Z-Hisobotlar arxivi** qo'shildi — har bir yopilgan smena saqlanadi va istalgan vaqtda `Chek / Chop` orqali qayta chiqarish mumkin.
  - Yangi smena boshlang'ich kassa qoldig'i `0 so'm` dan toza boshlanadi.
- **Mahsulot qo'shishda Ta'minotchi bog'lash:**
  - `Qo'shish / Kirim -> Mahsulot qo'shish` oynasiga `Ta'minotchi (ixtiyoriy)`, 1-bosishda ta'minotchi tanlash tugmalari va `To'landi (bo'sh = qarz)` qo'shildi — boshlang'ich qoldiq avtomatik ta'minotchi hisobiga va kirim tarixiga yoziladi.
- **`1024×768` Monoblock ekraniga 100% moslashuv:**
  - `Ta'minotchilar` (`+998` telefon inputi 2-qatorli keng karta, o'ng panel va bo'sh joy tuzatildi), `Hisobotlar / Tizim Sozlamalari` (barcha input va tugmalar o'ng chetdan chiqmaydi), `Qo'shish / Kirim`, `Topbar` (`×` tugmasi), `Ombor` va `Kassa` to'liq moslandi.
- **Windows sensorli klaviaturasi balandligini jonli aniqlash:**
  - Windows o'z Touch Keyboard'i ochilganda oyna avtomatik tepaga ko'tariladi (`Login`, `Sozlamalar`, `Kirim`, `Kassa`).
- **Ilova ichida ko'rinadigan versiya nishonchasi (`v1.0.1`):**
  - Chap menyuda joriy versiya aniq ko'rinib turadi.

---

## v1.0.0 (2026-11-28)
**Installer:** `dist/BariBiz_Setup_v1.0.0.exe` | **Mobile APK:** `dist/BariBiz_Mobile_v1.0.0.apk`

- Yagona mustaqil `BariBiz.exe` (Rust + Slint + SQLite WAL/FTS5 + ichki Wi-Fi sinxron server `:8080` + UDP avto-topish `:45880`).
- Mahsulotni xavfsiz o'chirish (`O'chirish`, Desktop + Mobile sinxronizatsiyasi).
- Enterprise tezlik optimizatsiyasi (0% bo'sh CPU, `drop-shadow-blur`siz, Win32 `SendInput` sensorli klaviatura, aniq raqamli inputlar).
- Toza 0 ta demo tovar bilan ishga tushish va Inno Setup Windows o'rnatuvchisi.
