# Veb back-office (do'kon egasi paneli): imkoniyatlar xaritasi, yetishmayotgan API va reja

Sana: 2026-12-28. Usul: (1) repodagi kodni o'qish (`desktop/ui/screens`, `desktop/src/callbacks`, `mobile/lib/features`,
`web/src/pages`, `backend/api/openapi.yaml`, `backend/internal/handlers`, `docs/SYNC_PROTOCOL.md`); (2) ochiq veb-qidiruv
(raqobatchilarning yordam va marketing sahifalari). Hech narsa build qilinmadi va ishga tushirilmadi.

Belgilar: **[TASDIQLANMADI]** = manba sahifasidan tasdiqlab bo'lmadi yoki faqat taxmin. Kod bo'yicha xulosalar fayl va
callback nomlaridan olingan; har bir funksiyaning ichki mantig'i to'liq o'qilmadi, shuning uchun "bor" degani
"UI/callback mavjud" degani.

---

## 0. Qisqa xulosa

- Hozirgi veb (`web/`) faqat landing + ro'yxatdan o'tish + kirish + kabinet (do'konlar ro'yxati, litsenziya holati,
  qurilma sessiyalarini uzish, yangi do'kon qo'shish). "Tarif tanlash" tugmasi o'chiq ("Tez orada").
- Serverda do'kon ma'lumotlari bo'yicha ko'p endpoint bor (`/api/v1/products`, `/shifts`, `/analytics/*`,
  `/reports/*`, `/dashboard/*`, `/movements`), lekin **hammasi qurilma Bearer tokeni bilan** (`requireAuth`).
  Veb esa `bz_web` cookie bilan ishlaydi va `web.go` izohiga ko'ra ikki kalit bir-birining endpointida ishlamaydi.
  Demak veb uchun **deyarli butun do'kon API'si yetishmaydi**: kerakli narsa `/api/v1/web/shops/{shop_id}/...`
  ostida cookie + akkaunt-do'kon bog'lanishini tekshiradigan qatlam.
- Yozish amallari uchun yangi mantiq kerak emas: veb ham telefon kabi **o'sha sync log'ga event yozadi**
  (`product_upsert`, `stock_intake`, `writeoff`, `stock_adjust`, `supplier_tx`, `customer_debt_tx`, `staff_upsert`,
  `handover_accept`). Kassalar ularni `sync/pull` orqali oladi. Mavjud qoidalar (katalogda yangi `updated_at`
  yutadi, qoldiq faqat delta eventlar bilan o'zgaradi) oflayn kassalar bilan to'qnashuvni hal qiladi.
- Sinxronlanmaydigan narsalar (chek sozlamalari, do'kon sozlamalari, soliq maydonlari `product_tax`,
  mijoz/ta'minotchi ismini tahrirlash, ta'minotchi `deadline_at`, tezkor tovarlar bo'limlari) uchun **yangi event
  turlari** kerak, aks holda vebdagi tahrir kassaga yetib bormaydi.
- Obuna to'lovi uchun serverda hech narsa yo'q (to'lov provayderi, tarif, hisob-faktura): bu alohida katta ish.

---

## 1. Desktop imkoniyatlari (aniq ro'yxat)

Manba: `desktop/ui/components/sidebar.slint` (menyu), `desktop/ui/main.slint` (`ombor-tab` raqamlari),
`desktop/ui/screens/*.slint`, `desktop/src/callbacks/*.rs` (`on_*` callback nomlari).

### 1.1 Kassir rejimi (yashil)
Menyu: Sotuv, Nasiyalar, X-Hisobot, Z-Hisobot, Vozvrat, Cheklar, Kassa pul.

| Imkoniyat | Manba (ekran / callback) |
|---|---|
| Shtrix-kod/qidiruv bilan sotuv, savatcha (+/-, o'chirish, blok/dona rejimi) | `kassa_screen.slint`; `cart.rs`: `on_inc_qty`, `on_dec_qty`, `on_remove_item`, `on_toggle_pack_mode`, `on_search_*`, `on_quick_add_barcode` |
| Bir nechta savatcha (kutishdagi cheklar) | `cart.rs`: `on_new_cart`, `on_select_cart_slot` |
| Tarozi tovari (og'irlik kiritish) | `weight_modal.slint`; `on_weight_*`, `on_edit_cart_weight` |
| Chegirma | `on_discount_input_changed` (xodim limiti `max_discount_pct`) |
| To'lov: naqd, karta, aralash, nasiya; banknot tugmalari; "chek kerak emas" | `pay_widgets.slint`, `mixed_modal.slint`; `on_pay_cash_now`, `on_pay_card_now`, `on_pay_rest`, `on_toggle_no_receipt`, `nasiya.rs`: `on_mixed_customer_search` |
| DataMatrix (Asl belgisi) skaneri, GS1 parser | `shift.rs`: `on_scan_char`, `on_scan_flush`; `hardware/scanner.rs` |
| Tezkor tovarlar (bo'limlar bo'yicha tugmalar) | `kassa_chrome.slint`; boshqaruvi Omborda (`tags.rs`: `on_quick_*`) |
| Cheklar ro'yxati (sana/filtr), qayta chop etish | `receipts_view.slint`; `checkout.rs`: `on_receipts_*`, `on_reprint_*` |
| Vozvrat (chek tanlab yoki chek QR'ini skanerlab, qisman) | `refund_modal.slint`; `on_refund_*` |
| Kassa pul kirim/chiqim (inkassatsiya) | `cash_op_modal.slint`; `cashop.rs` |
| X-hisobot (ochiq smena, chop etish), yopilgan Z arxivi | `x_report_view.slint`; `on_print_x_report` |
| Z-hisobot: smenani yopish, kupyura bo'yicha sanash, "ko'r" yopish, farq sababi, chop etish, avto-zaxira | `z_close_screen.slint`, `shift_modal.slint`; `shift_screens.rs`: `on_z_*`, `on_shift_denom_select`, `on_shift_foreign_*` (boshqa kassirning smenasini yopish) |
| Nasiya mijozlari: qo'shish, qarz yozish, to'lov qabul qilish | `nasiya_screen.slint`; `nasiya.rs` |
| Kalkulyator, ekran klaviaturasi | `calculator_modal.slint`, `touch_keyboard.slint`; `keyboard.rs` |
| PIN bilan kirish, Ombor rejimiga o'tish, mavzu (och/to'q) | `login_screen.slint`, `pin_modal.slint`; `auth.rs` |

### 1.2 Ombor / Egasi rejimi (to'q sariq)
Menyu: Bosh sahifa (jurnal), Ombor, Qo'shish/Kirim, Analitika*, Ta'minotchi, Chiqim, Hisobotlar*, Tezkor tovarlar,
Teglar, Smenalar*, AI yordamchi*, Xodimlar* (* = faqat `owner-tabs`, ya'ni egasi yoki ruxsatli xodim).

| Imkoniyat | Manba |
|---|---|
| Ombor jadvali: qoldiq (blok + dona), kelish/sotuv narxi, foyda; filtrlar: Kam, Tugagan, Sotilmayapti, Muddati, Buyurtma | `ombor_screen.slint`; `ombor.rs`: `on_select_ombor_filter` |
| Buyurtma ro'yxati (reorder) | `ombor_screen.slint` ("Buyurtma ro'yxati") |
| Tovar kartasi: nom, shtrix-kod (generatsiya), SKU (avto), kategoriya, ta'minotchi, sotish birligi (dona/kg/litr/metr), qadoq turi va soni, blok/dona kelish va sotuv narxi, min/max qoldiq, markirovka, soliq (MXIK, QQS %, o'ram kodi), o'chirish | `intake_modal.slint` (ProductForm), `tax_fields.slint`; `ombor.rs`: `on_save_product`, `on_generate_barcode`, `on_delete_product`; `kirim.rs`: `on_pf_*` |
| Kirim (partiya): ko'p qatorli, ta'minotchi, blok/dona narx, yaroqlilik muddati, to'langan summa (bo'sh = qarz) | `kirim_screen.slint`; `kirim.rs`: `on_kirim_*` |
| Tezkor kirim bitta tovarga | `ombor.rs`: `on_quick_intake`, `on_save_intake` |
| Ta'minotchilar: qo'shish, qarz/to'lov/avans yozish, to'lov muddati (kalendar), tarix | `analytics_suppliers_tab.slint`; `suppliers.rs` |
| Chiqim (hisobdan chiqarish): sabab (muddati o'tgan, singan, yo'qolgan, o'zimizga, namuna, boshqa), tannarx summasi | `analytics_writeoff_tab.slint`; `writeoff.rs` |
| Harakatlar jurnali (kirim / chiqim / kassadan sotuv / narx o'zgargan), davr filtri | `home_screens.slint` (JournalScreen); `tags.rs`: `on_journal_*` |
| Tezkor tovarlar boshqaruvi (bo'lim yaratish/nomlash/ko'chirish) | `home_screens.slint` (QuickScreen); `on_quick_*` |
| Narx teglari: tanlash, "narxi o'zgarganlar", hajm/ko'rinish, nusxa soni, test, chop etish (TSPL/ESC-POS) | `home_screens.slint` (TagsScreen); `on_tags_*`; `hardware/printer.rs` |
| Analitika: bugun va 7 kun, haftalar, oylar, TOP-5, yalpi foyda, to'lov turlari, "diqqat talab qiladi" | `analytics_period_tab.slint` |
| Smenalar: davr/kassa/kassir filtri, smena hisobotini ochish, majburan yopish, naqdni qabul qilish (handover), qayta chop | `shifts_screen.slint`; `staffmgmt.rs`: `on_shifts_*` |
| Xodimlar: yangi xodim, rol (Kassir/Omborchi/Egasi), PIN (tasodifiy), telefon, ruxsatlar (chegirma limiti, vozvrat, tannarx/foydani ko'rish, analitika/smenalar), ishdan bo'shatish/qayta faollashtirish | `staff_screen.slint`; `on_staff_*` |
| AI yordamchi (savol, tasdiq bilan amal, ruxsat darajalari, amallar jurnali) | `assistant_screen.slint`; `assistant.rs` |
| Sozlamalar ("Hisobotlar" ichida): do'kon profili, chek (nom, manzil, shior, oxirgi yozuv, kirill CP866, vozvrat QR), kassa raqami, printer tanlash/test, chop etish jurnali, nusxa soni | `analytics_settings_tab.slint`; `receipt_cfg.rs` |
| Qurilmalar/sessiyalar (uzish), mobil ilovani QR bilan ulash, akkauntni bog'lash | `devices.slint`, `qr_pairing_modal.slint`; `devices.rs`, `system.rs`: `on_open_qr_pairing`, `on_link_account` |
| Zaxira (backup) va bazani nolga tushirish | `system.rs`: `on_backup_now`, `on_reset_database` |
| Litsenziya faollashtirish, yangilanish o'rnatish, "Dastur haqida" | `license.rs`, `updates.rs` |

---

## 2. Mobil ilova (Flutter) imkoniyatlari

Manba: `mobile/lib/features/*`. Pastki menyu: Bugun, Ombor, Smenalar, Tahlil, POS Ulash.

| Modul | Nima qiladi | Server bilan |
|---|---|---|
| `today` | Bugungi savdo | `GET /reports/today` |
| `warehouse` | Qoldiq ro'yxati, tovar kartasi, tez narx o'zgartirish, tez kirim, yetkazib berish sessiyasi (skaner bilan kirim), chiqim, buyurtma ro'yxati, harakatlar | `GET /products`, `/movements`, `/reports/reorder`; yozish `sync/push` (`product_upsert`, `stock_intake`, `writeoff`, `stock_adjust`) |
| `warehouse/receipt` | Ta'minotchi nakladnoyini AI bilan o'qib kirim (rozilik dialogi) | `POST /ai/receipt` |
| `stocktake` | Kamera bilan inventarizatsiya, blok+dona, farqlar | `inventory_audit` event |
| `shifts` | Smenalar, tafsilot, naqdni qabul qilish | `GET /shifts`, `/shifts/summary`, `/shifts/{id}`, `POST /shifts/{id}/accept` |
| `analytics` | Tovar tahlili (tezlik, zaxira yetishi, oxirgi sotuv), tavsiyalar, "agar narx..." hisobi, AI tushuntirish | `/analytics/products`, `/analytics/products/{id}`, `/analytics/insights`, `/analytics/whatif` |
| `settings` | Qurilmalar, QR ulash/tasdiqlash, profil, tarif kartasi, rozilikni qaytarish | `/devices`, `/sessions*`, `/auth/qr/*`, `/auth/link/claim` |

Mobilda yo'q: nasiya (mijozlar), ta'minotchilar ledger'i, xodimlar/PIN, narx teglari, sozlamalar, cheklar ro'yxati.

---

## 3. Imkoniyatlar paritet matritsasi

Belgilar: ✅ bor, ◐ qisman, — yo'q. "Server API" ustuni: B = Bearer (qurilma) endpointi bor, W = veb cookie endpointi
bor, E = faqat sync event orqali yozish mumkin, — = yo'q. "Veb uchun yetishmaydi" = veb paritetga erishishi uchun kerakli
endpoint (hammasi `/api/v1/web/shops/{shop_id}` ostida taklif qilinadi; quyida qisqa yo'l bilan yozilgan).

| Imkoniyat | Desktop | Mobil | Veb (hozir) | Server API | Veb uchun yetishmaydi |
|---|---|---|---|---|---|
| Kirish / ro'yxatdan o'tish | PIN + akkaunt | QR/link | ✅ | B + W | — |
| Do'konlar ro'yxati, litsenziya holati | ◐ | ◐ | ✅ | W (`/web/me`) | — |
| Qurilma sessiyalari, uzish | ✅ | ✅ | ✅ | B + W | — |
| Qurilmalar holati (heartbeat, pending, backup) | — | ◐ | — | B (`/devices`) | `GET /devices` |
| Bosh sahifa: bugungi savdo, foyda | ✅ | ✅ | — | B (`/reports/today`, `/dashboard/today`) | `GET /reports/today`, `GET /dashboard` |
| Tovarlar ro'yxati, qidiruv, filtrlar | ✅ | ✅ | — | B (`GET /products`) | `GET /products` (+ filtr: kam/tugagan/muddati/sotilmayapti) |
| Tovar yaratish/tahrirlash/arxivlash | ✅ | ✅ | — | B (`POST /products`) + E | `POST /products`, `PATCH /products/{id}`, `POST /products/{id}/archive` |
| Ommaviy narx o'zgartirish / import (Excel) | — | — | — | — | `POST /products/bulk` (bitta partiyada ko'p `product_upsert`) |
| Kategoriyalar | ✅ (forma ichida) | ◐ | — | ◐ (tovar maydoni) | `GET /categories` (distinct) |
| Soliq maydonlari (MXIK, QQS) | ✅ | — | — | — (`product_tax` sinxronlanmaydi) | yangi event maydoni yoki `product_tax_upsert` |
| Kirim (partiya), muddati | ✅ | ✅ | — | E (`stock_intake`) | `POST /intakes`, `GET /intakes` (ro'yxat yo'q) |
| Chiqim (hisobdan chiqarish) | ✅ | ✅ | — | E (`writeoff`) | `POST /writeoffs`, `GET /writeoffs` |
| Qoldiq tuzatish | ✅ | ✅ | — | E (`stock_adjust`) | `POST /stock-adjust` |
| Inventarizatsiya | — | ✅ | — | E (`inventory_audit`) | `GET /audits` (veb faqat ko'rsin; sanash telefonda) |
| Harakatlar jurnali | ✅ | ✅ | — | B (`/movements`) | `GET /movements` |
| Buyurtma ro'yxati (reorder), prognoz | ✅ | ✅ | — | B (`/reports/reorder`, `/reports/forecast`) | `GET /reorder` + CSV/PDF (ta'minotchiga yuborish) |
| Ta'minotchilar: ro'yxat, qarz, to'lov, tarix | ✅ | — | — | ◐ (snapshot bo'limi, `dashboard/debts` jami) + E (`supplier_tx`) | `GET /suppliers`, `GET /suppliers/{id}/ledger`, `POST /suppliers`, `POST /suppliers/{id}/tx`; muddat/izoh uchun yangi event |
| Nasiya: mijozlar, qarz, to'lov | ✅ | — | — | ◐ (snapshot) + E (`customer_debt_tx`) | `GET /customers`, `GET /customers/{id}/ledger`, `POST /customers/{id}/tx`; mijoz yaratish/tahrir uchun `customer_upsert` event |
| Cheklar (sotuvlar) ro'yxati va tafsiloti | ✅ (o'z kassasi) | — | — | ◐ (faqat snapshot, kassa bo'yicha) | `GET /sales` (davr, kassa, kassir, to'lov turi), `GET /sales/{id}` |
| Vozvrat | ✅ | — | — | E (`sale` is_refund) | Vebda **qilinmaydi** (faqat ko'rish) |
| Kassa pul kirim/chiqim | ✅ | — | — | ◐ (snapshot) | `GET /cash-ops` |
| Smenalar, Z-hisobotlar, naqdni qabul qilish | ✅ | ✅ | — | B (`/shifts*`, `accept`) | `GET /shifts`, `GET /shifts/{id}`, `POST /shifts/{id}/accept`, Z PDF |
| X-hisobot (ochiq smena jonli) | ✅ | — | — | — (ochiq smena serverda yo'q) | heartbeat'ga ochiq smena jami qo'shish (ixtiyoriy) |
| Analitika: davr, TOP, foyda, to'lov turlari | ✅ | ✅ | — | B (`/analytics/*`, `/dashboard/stats`) | `GET /analytics/*`, `GET /reports/sales?from&to&group=day|week|month` |
| Aylanma (turnover), ABC, o'lik zaxira | ◐ | ◐ | — | ◐ (`/analytics/products` tezlik) | `GET /reports/turnover`, `GET /reports/abc` |
| Xodimlar va PIN, ruxsatlar | ✅ | — | — | E (`staff_upsert`) | `GET /staff`, `POST /staff`, `POST /staff/{id}/pin` (server PBKDF2 xesh qiladi) |
| Narx teglari | ✅ (printer) | — | — | — (tovar ma'lumoti yetadi) | Server shart emas: brauzerda PDF (A4 varaq) |
| Tezkor tovarlar bo'limlari | ✅ | — | — | — (sinxronlanmaydi) | yangi event `quick_layout_upsert` + endpoint |
| Do'kon va chek sozlamalari | ✅ | ◐ (profil) | ◐ (do'kon nomi) | — (sinxronlanmaydi) | yangi event `settings_upsert` + `GET/PUT /settings` |
| Printer sozlamalari, chop etish jurnali | ✅ | — | — | — | Desktopda qoladi |
| Zaxira / tiklash | ✅ (lokal) | — | — | B (`/restore/snapshot`), kunlik tenant backup | `GET /backups` (ro'yxat, yuklab olish) |
| AI yordamchi | ✅ | ◐ | — | B (`/ai/*`) | `POST /ai/assistant` veb varianti |
| Telegram bog'lash, xabarnomalar | — | — | — | Bot bor (`/bugun`, `/kam`, `/qarz`, kunlik digest) | `GET/PUT /notifications` (qaysi xabar, qachon) |
| Audit (kim nima qildi) | ◐ (jurnal, AI jurnali, o'chirilgan qatorlar) | — | — | ◐ (`sync_log` hammasini saqlaydi) | `GET /audit` (`sync_log` dan o'qiladigan ko'rinish) |
| Eksport Excel/PDF | ◐ (Z chop) | — | — | — | `GET /export/{report}.xlsx|csv` yoki brauzerda generatsiya |
| Obuna to'lovi, tariflar, hisob-faktura | — | ◐ (tarif kartasi) | ◐ (o'chiq tugma) | ◐ (`/license/*`, admin extend) | `GET /billing/plans`, `POST /billing/checkout`, provayder webhook, `GET /billing/invoices` |
| Veb foydalanuvchilar (buxgalter, menejer) | — | — | — | — (akkaunt = bitta egasi) | `account_shops` ga rol + taklif oqimi |

### 3.1 Yetishmayotgan API: guruhlab

1. **Veb qatlam (asos)**: `webAuth` + `shop_id` akkauntga tegishliligini tekshiruvchi middleware, so'ng mavjud
   store funksiyalarini qayta ishlatuvchi o'qish endpointlari: `products`, `movements`, `reports/today|reorder|forecast`,
   `dashboard/*`, `analytics/*`, `shifts*`, `devices`. Kod allaqachon bor, faqat boshqa autentifikatsiya bilan. (M)
2. **Yangi o'qish endpointlari** (serverda ma'lumot bor, endpoint yo'q): `sales` + `sales/{id}`, `intakes`, `writeoffs`,
   `audits`, `cash-ops`, `customers` + ledger, `suppliers` + ledger, `staff` (PIN xeshisiz), `audit` (`sync_log`). (M)
3. **Veb yozish = event yozish**: bitta ichki funksiya `appendWebEvent(shop, type, payload)` — `device_id = "web:<account_id>"`,
   `source: "web"`, `created_by` = akkaunt. Mavjud `processEvent` orqali o'tadi, shuning uchun proyeksiya va relay bir xil. (M)
4. **Yangi event turlari** (hozir sinxronlanmaydi): `customer_upsert`, `supplier_upsert` (nom, telefon, izoh, `deadline_at`),
   `settings_upsert` (chek matni, do'kon profili; printer emas), `quick_layout_upsert`, `product_tax` maydonlari. Desktopga
   ham ularni qo'llash va yuborish kodi kerak. Eski server noma'lum eventni saqlab relay qiladi (protokolda yozilgan),
   eski kassa esa uni e'tiborsiz qoldiradi — ya'ni moslik buzilmaydi. (L)
5. **Hisobotlar va eksport**: davr bo'yicha savdo/foyda, aylanma, ABC, to'lov turlari, kassir bo'yicha; XLSX/CSV. (M)
6. **Billing**: tariflar, to'lov provayderi (Payme/Click/Uzum — qaysi biri, shartnoma kerak) **[TASDIQLANMADI: provayder
   API shartlari o'rganilmadi]**, webhook -> litsenziyani uzaytirish (hozirgi admin `extend` mantig'i), hisob-fakturalar. (L)
7. **Ko'p foydalanuvchi va rollar** (veb uchun): egasi, menejer, buxgalter (faqat o'qish). (M)

---

## 4. Raqobatchilar back-office'lari nimani taklif qiladi

Manba belgisi: **[O]** = sahifa ochib o'qildi; **[Q]** = faqat qidiruv natijasidagi parcha (sahifa to'liq o'qilmagan,
ishonchliligi pastroq); **[TASDIQLANMADI]** = manba topilmadi. Mahsulotlar orasida chuqurlik bir xil emas: Square, Loyverse,
Lightspeed, Shopify, Toast hujjatlari yaxshi; Poster o'rtacha; Billz faqat bosh sahifa va narxlar sahifasi; iiko bo'yicha
rasmiy iikoWeb hujjati topilmadi.

### 4.1 Mahsulotlar bo'yicha

**Square Dashboard (Retail)**
- Bosh sahifa vidjetlari: to'lov turlari, tovar/kategoriya, mijozlar; davr filtri va hisobotga o'tish [Q]
  https://community.squareup.com/t5/Product-Updates/New-The-Dashboard-home-page-now-has-widgets/ba-p/679368
- Egasi ilovasi: Net/Gross sales, tranzaksiyalar, o'rtacha chek, oldingi davr bilan solishtirish [Q]
  https://squareup.com/help/us/en/article/5618-get-started-with-the-square-dashboard-app
- Ruxsatlar: Standard/Enhanced/Full darajadagi to'plamlar, keyin moslash; Plus tarifda 2 ta, Premium'da cheksiz [Q]
  https://squareup.com/help/us/en/article/5822-team-permissions
- Ombor: PO (Plus), transferlar (faqat Dashboard'da), sanoq va shtrix-kod yorliq chop etish (Plus), past qoldiq ogohlantirishi
  (bepul) [Q] https://squareup.com/gb/en/point-of-sale/retail/features/purchase-orders,
  https://squareup.com/us/en/square-university/inventory/square-for-retail-advanced-inventory-management-features
- Onboarding: "Get Started Guide" (bank, tovarlar, jamoa, joylashuvlar, 2 bosqichli tasdiq) [Q]
  https://square.com/help/us/en/article/5123-square-get-started-guide
- Audit jurnali, rejalashtirilgan hisobotlar, billing sahifasi: [TASDIQLANMADI].

**Loyverse Back Office**
- Real vaqt savdo, TOP tovar/kategoriya, to'lov turi, chegirma, soliq hisobotlari, smena bo'yicha kutilgan naqd, jadvalga
  eksport, tovarlarni CSV import/eksport, ko'p do'kon (tovar, xodim, mijoz markazda) [O] https://loyverse.com/back-office
- Ombor: PO, skaner bilan to'liq/qisman sanoq, tuzatishlar jurnali, zaxira tannarxi va potentsial foyda hisoboti [O] (o'sha
  sahifa); transferlar pullik "Advanced Inventory" qo'shimchasida (do'kon/oyiga €25) [Q] https://loyverse.com/advanced-inventory
- Rollar: har rolga belgilash katakchalari (POS uchun ~14, Back Office uchun ~16), jumladan "tannarxni ko'rish",
  "billingni boshqarish", "chekni bekor qilish"; Owner/Administrator/Manager/Cashier + o'z rollari; menejer PIN'i bilan bir
  martalik ruxsat [O] https://help.loyverse.com/help/how-manage-access-rights-employees
- Past qoldiq: har kuni 10:00 da egasiga va "tovarlarni boshqarish" huquqi borlarga email [Q]
  https://help.loyverse.com/help/low-stocks
- Billing: qo'shimchalar Settings -> Billing & Subscriptions ichida yoqiladi, 14 kun sinov [Q]
  https://help.loyverse.com/help/advanced-inventory-management, https://loyverse.com/pricing
- Integratsiya: Xero/QuickBooks (Amaka orqali), 40+ marketplace [Q] https://loyverse.com/marketplace/xero-amaka

**Lightspeed Retail X-Series**
- Rollar: bir rol = bir xil ruxsatlar; Admin o'zgarmaydi, Cashier/Manager/o'z rollari tahrirlanadi [Q]
  https://x-series-support.lightspeedhq.com/hc/articles/224864827
- Rejalashtirilgan hisobotlar: kunlik/haftalik/oylik email [Q]
  https://x-series-support.lightspeedhq.com/hc/en-us/articles/33409035984667-December-January-product-updates-roundup
- Audit: Settings -> Event log (kirishlar), API'da audit-events [Q] https://x-series-api.lightspeedhq.com/reference
- Ombor: reorder point + ogohlantirish, PO, buyurtmasiz qabul, do'konlararo transfer, sanoq (Scanner ilovasida ham), yorliq
  chop etish [Q] https://www.lightspeedhq.com/pos/retail/inventory-management/,
  https://www.lightspeedhq.com/products/retail/features/

**Shopify admin (POS)**
- Har xodimga alohida PIN; o'z POS rollari va menejer PIN tasdig'i faqat POS Pro'da [Q]
  https://help.shopify.com/en/manual/sell-in-person/shopify-pos/staff-management/understanding-pos-staff-management
- Transferlar (alohida "Manage transfers" ruxsati), PO adminda, skaner bilan tez sanoq [Q]
  https://changelog.shopify.com/posts/print-packing-slips-for-inventory-transfers, https://www.shopify.com/pos/features
- Past qoldiq hisoboti sotuv tezligi va yetkazish muddatiga qarab (Pro) [Q] https://www.shopify.com/ph/pos/features.html

**Toast Web**
- Ruxsatlar raqamlangan toifalarda (1.x–8.x), lavozimga biriktiriladi; ruxsat o'zgargach qurilmalarni qayta sinxronlash kerak [Q]
  https://support.toasttab.com/en/article/Access-Permissions-Reference
- Eksport: filtrlangan hisobot, o'z ustunlari bilan, yuklab olish yoki email havola; avtomatik tungi eksport [Q]
  https://support.toasttab.com/en/article/Export-a-Filtered-Report-With-Custom-Columns,
  https://support.toasttab.com/en/article/Automated-Nightly-Data-Export-1492723819691

**Poster POS**
- Analitika, P&L, moliya, pul oqimi; Poster Connect bilan tarmoq; Xero va ochiq API; Poster Boss egasi ilovasi; 15 kun sinov;
  24/7 yordam, bilim bazasi, WhatsApp [O] https://joinposter.com/en
- Huquqlar lavozimdan; konsolga email bilan, kassaga faqat PIN bilan [Q]
  https://knowledge-base.joinposter.com/en/how-to-add-an-employee
- Konsolda ochilgan inventarizatsiya kassada ko'rinadi va farqlarni avtomatik tuzatadi [Q]
  https://knowledge-base.joinposter.com/en/how-to-work-with-inventory
- Kassadagi chiqim sabab kodi bilan [Q] https://knowledge-base.joinposter.com/en/how-to-write-off-items-at-the-pos;
  omborlararo transfer manfiy qoldiqqa ham ogohlantirish bilan ruxsat [Q]
  https://knowledge-base.joinposter.com/en/how-to-make-a-transfer-between-storage-locations

**Billz (O'zbekiston)**
- Tovar, do'kon, sotuvchi, moliya hisobotlari; P&L, pul oqimi; savdo/kassa/TOP hisobotlari Telegram bot orqali; menejer bilan
  onboarding (tovar yuklash, uskuna, xodim o'qitish); 7 kun sinov; ma'lumot ko'chirish; ochiq API (docs.billz.io) [O]
  https://billz.io
- Narxlar (oyiga so'm): Lite 99k, Start 299k, Advanced 499k, Pro 999k; qo'shimcha do'kon +179k; yillikka 20% chegirma [O]
  https://billz.io/prices
- Narxlar sahifasida sanalgan imkoniyatlar: lavozim bo'yicha huquqlar, begona qurilmadan kirishni bloklash, kirish haqida
  Telegram xabari, to'liq/qisman sanoq, transfer, o'z dizayneri bilan narx tegi, onlayn do'kon va Telegram bilan qoldiq
  sinxroni, Payme/Click/Apelsin, Excel eksport va Excel'dan tovar import, oflayn kassa va sanoq ilovasi [O]
  https://billz.io/prices. Qaysi tarifda qaysi imkoniyat borligi: [TASDIQLANMADI]. Fiskal/OFD: [TASDIQLANMADI].

**iiko (iikoWeb / iikoOffice)**
- "Aqlli ombor + mobil inventarizatsiya", hisobot konstruktori, bulutda tayyor hisobotlar, tarmoq uchun markaziy ombor/moliya/
  xodimlar, franshiza, EGAIS, markirovka, ta'minotchi bilan EDO, agregatorlar, API [O] https://iiko.ru/solutions
- iikoWeb rollari, audit, eksport, onboarding, billing: [TASDIQLANMADI].

### 4.2 Oflayn kassa va back-office tahrirlari (raqobatchilarda)
- Lightspeed K-Series (restoran mahsuloti): back-office'dagi yangi foydalanuvchi, sozlama, tovar/narx "internet qaytmaguncha
  POS'da ko'rinmaydi"; POS saqlagan ma'lumotni ulanganda yuboradi [O]
  https://k-series-support.lightspeedhq.com/hc/en-us/articles/53028167251867-Offline-POS-functionality
- Lightspeed X-Series: tovar va mijoz ma'lumoti qurilmada keshlanadi, oflayn sotuvlar ulangach 1–2 daqiqada, qo'lda "Sync"
  tugmasi ham bor [Q] https://x-series-support.lightspeedhq.com/hc/en-us/articles/25534043015195-Syncing-Offline-Sales-in-Retail-POS-X-Series
- Toast: menyu o'zgarishlari tizim onlayn bo'lgach qo'llanadi [Q]
  https://support.toasttab.com/en/article/Online-Ordering-During-Offline-Mode; oflaynda qayta sinxron o'chiriladi (lokal
  ma'lumot o'chmasin), qurilmalar bir-biri bilan sinxronlanmaydi, chek raqamlash davom etadi [O]
  https://doc.toasttab.com/doc/platformguide/platformOfflineMode.html
- Loyverse: oflayn cheklar "Unsynced" belgisi bilan, avtomatik sinxron; oflaynda vozvrat va mijoz tahriri bloklanadi, qoldiq
  ko'rsatilmaydi, sinxronlanmagan chek bor ekan chiqish (logout) bloklanadi [O] https://help.loyverse.com/help/offline-work-of-pos
- Shopify POS: oflaynda tovar yaratib bo'lmaydi; buyurtma va qoldiq ulanganda sinxronlanadi [O]
  https://help.shopify.com/en/manual/sell-in-person/shopify-pos/selling-offline/offline-features
- Square: oflayn to'lovlar 72 soat ichida yuklanadi yoki muddati tugaydi; kun yopish hisoboti oflaynda yo'q [O]
  https://squareup.com/help/us/en/article/7775-process-offline-payments-faq
- **Hech bir vendor "last-write-wins" kabi to'qnashuv qoidasini hujjatlashtirmagan.** Umumiy naqsh: katalog manbai
  back-office, uning tahrirlari navbatda turadi va qurilma ulanganda oladi; qurilma faqat sotuvlarni yuboradi. Buni
  "oxirgi yozish yutadi" deb atash bizning xulosamiz [TASDIQLANMADI]. Bari Biz! bu yerda kuchliroq: qoldiq delta eventlar
  bilan, katalog `updated_at` bilan aniq qoida asosida birlashadi (`docs/SYNC_PROTOCOL.md`).

### 4.3 Qisqa jadval
(✓ = yuqorida manbasi bor, ? = tasdiqlanmadi, P = pullik tarif/qo'shimcha)

| Imkoniyat | Square | Loyverse | LS X | Shopify | Toast | Poster | Billz | iiko | **Bari Biz! veb reja** |
|---|---|---|---|---|---|---|---|---|---|
| KPI dashboard | ✓ | ✓ | ? | ? | ? | ✓ | ✓ | ✓ | Bosqich 1 |
| Ko'p do'kon | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓P | ✓ | Bor (akkauntda 10 tagacha do'kon), umumiy hisobot yo'q |
| Ruxsat katakchalari | ✓P | ✓ | ✓ | ✓P | ✓ | ✓ | ✓ | ? | Desktopda bor; vebda Bosqich 3/7 |
| PIN / menejer tasdig'i | ✓ | ✓ | ? | ✓ | ? | ✓ | ? | ? | Desktopda bor (vozvrat `approved_by`) |
| Audit / event jurnali | ? | faqat tuzatishlar | ✓ | ? | ? | ? | ? | ? | `sync_log` tayyor; Bosqich 7 |
| Excel/CSV eksport | ? | ✓ | ? | ? | ✓ | ? | ✓ | ? | Bosqich 4 |
| Rejalashtirilgan hisobot | ? | ? | ✓ | ? | tungi eksport | ? | Telegram | ? | Telegram kunlik digest bor |
| Past qoldiq ogohlantirish | ✓ | ✓ | ✓ | ✓P | ✓ (5 qat'iy) | ? | ? | ? | Bot `/kam` bor |
| PO (ta'minotchiga buyurtma) | ✓P | ✓ | ✓ | ✓P | ? | ? | ? | ? | Reorder ro'yxati bor, PO hujjati yo'q |
| Transfer | ✓ | ✓P | ✓ | ✓P | ? | ✓ | ✓ | ✓ | Yo'q (bir do'kon ichida kerak emas) |
| Sanoq | ✓P | ✓ | ✓ | ✓P | ? | ✓ | ✓ | ✓ | Mobilda bor |
| Narx tegi chop etish | ✓P | ✓ | ✓ | ? | ? | ? | ✓ | ? | Desktopda bor; vebda PDF |
| Egasi mobil ilovasi | ✓ | ✓ | skaner | ? | ✓ | ✓ | ✓ | ? | Bor (Flutter) |
| Onboarding | ✓ | ? | ? | ? | ? | ✓ | menejer | menejer | Bosqich 7 |
| Admin ichida billing | ? | ✓ | ? | ? | ? | ? | ? | ? | Bosqich 5 |

### 4.4 Ko'chirib olishga arziydigan naqshlar
1. Rol uchun katakchali ruxsatlar va **alohida "back-office'ga kirish" kaliti**; "tannarxni ko'rish" va "billingni
   boshqarish" alohida ruxsat (Loyverse). Bizning desktop xodim ruxsatlari bunga yaqin — vebda ham shu ro'yxat.
2. Menejer PIN'i bilan bir martalik ruxsat (Loyverse, Shopify) — desktopda vozvrat uchun bor.
3. Har kuni belgilangan vaqtda faqat ombor huquqi borlarga past qoldiq dayjesti, hech narsa kam bo'lmasa yuborilmaydi (Loyverse);
   Billz email o'rniga Telegram ishlatadi — bizga ham Telegram mos.
4. Back-office'da ochilgan sanoq qurilmada paydo bo'ladi va farqlar avtomatik tuziladi (Poster) — veb "sanoq topshirig'i"
   yaratadi, telefon bajaradi.
5. Sabab kodli chiqim, back-office'da "kassadan" belgisi bilan (Poster) — bizda sabablar bor.
6. Email havolali eksport va tungi avtomatik eksport (Toast).
7. Oflayn qoidalar: "Sinxronlanmagan" belgisi va sinxronlanmagan ma'lumot bor ekan chiqishni bloklash (Loyverse); oflaynda
   qayta sinxronni o'chirish (Toast); back-office tahrirlari ulanganda qo'llanishini ochiq aytish (Lightspeed); qo'lda
   "hozir sinxronlash" tugmasi.
8. Admin ichidan sinov va qo'shimchalarni yoqish (Loyverse), do'kon bo'yicha qo'shimcha narx (Billz).
9. Kirishlar jurnali (Lightspeed) va har yangi kirish haqida Telegram xabari (Billz) — bizda Telegram bot bor, qo'shish arzon.
10. Mahalliy raqobat (Billz) Excel import/eksport, Payme/Click, Telegram hisobotlarini asosiy imkoniyat sifatida sotadi —
    bular vebning birinchi bosqichlarida bo'lishi kerak.

---

## 5. Nima desktopda qoladi, nima vebda xavfsiz tahrirlanadi

### 5.1 Faqat desktop (veb hech qachon qilmaydi)
- **Sotuv, vozvrat, smena ochish/yopish, kassa pul kirim/chiqim.** Ular kassaning lokal holatiga (tortmadagi naqd, chek
  raqami `K<n>-<raqam>`, DataMatrix `sold_markings`, oflayn tranzaksiya) bog'liq. Vebdan sotuv yaratish chek raqamlari va
  markirovka unikalligini buzadi.
- **Qurilmalar**: printer tanlash/test, chop etish jurnali, skaner, tarozi, kassa raqami (server `kassa-no` faqat taklif
  beradi), ekran/mavzu, lokal zaxira va bazani nolga tushirish, yangilanish o'rnatish.
- **Egasi PIN'i**: protokolga ko'ra kassa uni eventdan hech qachon almashtirmaydi; vebda ko'rsatish ham, o'zgartirish ham
  mantiqsiz (egasi har kassada o'zi o'zgartiradi). Veb buni ochiq aytishi kerak.
- **Ochiq smenaning jonli X-hisoboti**: serverda faqat yopilgan smenalar bor; vebda "oxirgi heartbeat'dagi taxminiy" ko'rinish
  bo'lishi mumkin, lekin X-hisobot emas.

### 5.2 Vebda xavfsiz (event sifatida)
| Amal | Event | To'qnashuv qoidasi (mavjud) | Izoh |
|---|---|---|---|
| Tovar nomi, narxi, shtrix-kod, qadoq, min/max, arxiv | `product_upsert` | Yangi `updated_at` yutadi; server vaqti bilan muhrlanadi (`POST /products` kabi) | Kassa oflayn bo'lsa, ulanganda oladi. Vebda "N ta kassa hali olmagan" belgisi kerak (heartbeat/pull kursori orqali) |
| Narx o'zgarishi | `product_upsert` | Yuqoridagi | Kassadagi **ochiq savatchadagi** narx o'zgarmasin (desktop tekshirishi kerak **[TASDIQLANMADI: hozirgi xatti-harakat o'qilmadi]**); teglar "narxi o'zgarganlar" ro'yxatiga tushadi (desktopda bor) |
| Kirim, chiqim, qoldiq tuzatish | `stock_intake`, `writeoff`, `stock_adjust` | Delta, kommutativ, qisqartirilmaydi (manfiy qoldiq ruxsat) | Vebda "qoldiqni X ga tenglash" emas, **delta** yozish kerak: egasi 50 ko'radi, kassa oflaynda 3 ta sotgan bo'lsa, "50 qil" noto'g'ri; "+N / -N" yoki server hisoblagan delta + ogohlantirish |
| Ta'minotchi/mijoz qarz va to'lov | `supplier_tx`, `customer_debt_tx` | Ledger qatori id bo'yicha idempotent, delta yig'indisi | Xavfsiz |
| Xodim qo'shish, PIN, ruxsat, bo'shatish | `staff_upsert` | Egasi qatori himoyalangan | PIN vebda kiritilsa, server PBKDF2 (`desktop/src/db/security.rs` formati) bilan xeshlaydi, PIN qayta ko'rsatilmaydi |
| Naqdni qabul qilish | `handover_accept` | Faqat `pending` smena | Mobil bilan bir xil endpoint |
| Do'kon/chek sozlamalari, tezkor tovarlar | yangi eventlar | Yangi `updated_at` yutadi (butun hujjat) | Kerak: desktopda qo'llash kodi |

### 5.3 Vebga qo'shimcha qoidalar
1. Veb **hech qachon** lokal jadvalni to'g'ridan-to'g'ri o'zgartirmaydi: har bir yozish = `sync_log` ga event, keyin proyeksiya.
   Bu audit jurnalini bepul beradi (kim, qachon, qaysi qurilmadan).
2. Vebdagi har bir yozish formasi **server javobini** ko'rsatadi: "Saqlandi. Kassalar: 2/3 oldi" (oxirgi pull kursori >= event seq).
3. Optimistik qulf: forma ochilgandagi `updated_at` yuboriladi; server yangiroq versiyani ko'rsa `409` qaytaradi va
   farqni ko'rsatadi (oflayn kassa tahriri yo'qolmasin). Hozirgi "yangisi yutadi" qoidasi sukut bo'yicha qoladi.
4. SKU to'qnashuvi: server suffiks qo'yadi (`879-2`); veb buni darhol ko'rsatadi.
5. Shtrix-kod to'qnashuvi: kassa o'z mahsulotini saqlaydi va WARN yozadi; vebda saqlashdan oldin unikallik tekshiruvi kerak.
6. O'lchov birligini (dona <-> kg) qoldig'i yoki tarixi bor tovarda o'zgartirish taqiqlangan (protokol) — vebda ham.

---

## 6. Tavsiya etilgan veb IA (menyu va sahifalar)

Yuqorida: do'kon tanlagich (ko'p do'kon), sana diapazoni (Bugun / Kecha / 7 kun / Oy / Ixtiyoriy), qidiruv, sinxron holati.

1. **Bosh sahifa** — bugungi tushum, foyda, cheklar soni, o'rtacha chek, to'lov turlari; 7/30 kunlik grafik; "Diqqat":
   kam qoldiq, muddati yaqin, ta'minotchiga to'lov muddati, kassalar holati (oflayn > 30 daq, sinxron xatosi), qabul
   qilinmagan smenalar.
2. **Savdo**
   - Cheklar (filtr: kassa, kassir, to'lov turi, vozvrat; chek tafsiloti)
   - Smenalar va Z-hisobotlar (farq, sabab, naqdni qabul qilish, PDF)
   - Kassa pul harakatlari
3. **Tovarlar**
   - Katalog (jadval: nom, shtrix-kod, kategoriya, qoldiq blok+dona, narxlar; ommaviy tahrir; Excel import/eksport)
   - Kategoriyalar
   - Narx teglari (tanlash, "narxi o'zgarganlar", PDF)
   - Tezkor tovarlar (kassadagi tugmalar)
4. **Ombor**
   - Qoldiqlar (filtrlar: kam, tugagan, sotilmayapti, muddati)
   - Kirimlar (ro'yxat + yangi kirim)
   - Chiqimlar
   - Inventarizatsiyalar (natijalar; sanash telefonda)
   - Harakatlar jurnali
   - Buyurtma ro'yxati (ta'minotchi bo'yicha guruhlangan, PDF/Telegram yuborish)
5. **Hamkorlar**
   - Ta'minotchilar (qarz, muddat, to'lov, tarix)
   - Mijozlar / Nasiya (qarz, to'lov, tarix, eslatma)
6. **Hisobotlar**
   - Savdo va foyda (kun/hafta/oy), aylanma, ABC, o'lik zaxira, kassir bo'yicha, kategoriya bo'yicha
   - Eksport (XLSX/CSV/PDF), rejalashtirilgan hisobotlar (Telegram/email)
7. **Xodimlar** — ro'yxat, rol, PIN, ruxsatlar, smenalar tarixi.
8. **Sozlamalar**
   - Do'kon profili va chek matni
   - Kassalar va qurilmalar (heartbeat, versiya, sessiyani uzish, mobil ulash)
   - Xabarnomalar (Telegram)
   - Veb foydalanuvchilar va rollar
   - Audit jurnali
   - Zaxira nusxalar
9. **Obuna** — joriy tarif, muddat, to'lov, hisob-fakturalar, qurilmalar limiti.
10. **Yordam** — qo'llanma (`docs/smena-qollanma.md` kabi materiallar), video, Telegram orqali aloqa.

---

## 7. Bosqichli reja

Harajat: S = bir necha kun, M = 1-3 hafta, L = bir oydan ko'p (bir dasturchi uchun taxmin).

| Bosqich | Mazmun | Harajat | Bog'liqlik |
|---|---|---|---|
| **0. Asos** | `/web/shops/{id}/*` middleware (akkaunt-do'kon tekshiruvi, rate limit, CSRF/Origin tekshiruvi allaqachon bor), veb layout (sidebar, do'kon tanlagich, sana diapazoni), API klient | M | — |
| **1. Faqat o'qish** | Bosh sahifa, tovarlar/qoldiqlar, harakatlar, smenalar (+ naqd qabul qilish), analitika, reorder, qurilmalar holati | M | 0 (mavjud store funksiyalari) |
| **2. Ro'yxatlar** | Cheklar, kirimlar, chiqimlar, inventarizatsiyalar, kassa pul, mijozlar, ta'minotchilar, xodimlar — yangi o'qish endpointlari | M | 1 |
| **3. Xavfsiz yozish** | Tovar CRUD, narx o'zgartirish, kirim, chiqim, qoldiq delta, qarz/to'lov, xodim+PIN — `appendWebEvent`, "kassalar oldi" belgisi, 409 optimistik qulf | L | 2 |
| **4. Hisobotlar va eksport** | Davr hisobotlari, aylanma, ABC, XLSX/CSV/PDF, narx teglari PDF, ommaviy import (Excel) | M | 2 |
| **5. Obuna to'lovi** | Tariflar sahifasi, provayder integratsiyasi, webhook -> litsenziya uzaytirish, hisob-fakturalar | L | provayder shartnomasi |
| **6. Yangi eventlar** | `settings_upsert`, `customer_upsert`, `supplier_upsert`, `quick_layout_upsert`, soliq maydonlari — server + desktop | L | 3; desktop reliz |
| **7. Kengaytma** | Veb rollar (menejer/buxgalter), audit sahifasi, rejalashtirilgan hisobotlar, Telegram sozlamalari, demo do'kon, onboarding ro'yxati | M | 3 |

Tavsiya etilgan tartib: 0 -> 1 -> 2 -> 3 (tovar va narx birinchi, chunki egasi eng ko'p shuni so'raydi) -> 5 (daromad) -> 4 -> 6 -> 7.
Bosqich 1 tugashi bilan veb mobil ilova darajasiga yetadi; bosqich 3 dan keyin desktopning ombor qismi bilan teng.

---

## 8. UX tamoyillari

1. **Bir xil ma'lumot, bir xil so'zlar.** Desktopdagi atamalar: "Kirim", "Chiqim", "Nasiya", "Blok + dona", "Z-hisobot".
   Qoldiq har doim `6 blok + 2 dona / Jami: 38 dona` ko'rinishida, narxlar tabular raqamlar bilan, so'm butun son.
2. **Sinxron holati doim ko'rinadi.** Har bir yozishdan keyin: "Saqlandi, kassalarga yuborildi (2/3 oldi)". Oflayn kassa
   bo'lsa sariq belgi va oxirgi ko'ringan vaqt.
3. **Qoldiq delta bilan o'zgaradi.** "Tenglash" o'rniga "+/-" va sabab; inventarizatsiya telefonda.
4. **Xavfli amallar ikki bosqichli** (arxivlash, xodimni bo'shatish, qarzni yopish), har biri audit jurnaliga tushadi.
5. **Desktop qila oladigan, veb qila olmaydigan narsa yashirilmaydi**, balki tushuntiriladi ("Sotuv va vozvrat faqat
   kassada").
6. **Mobilga moslashgan (responsive)**: egasi vebni ko'pincha telefonda ochadi; jadvallar kichik ekranda kartochkaga aylanadi.
   Lekin to'liq telefon tajribasi Flutter ilovada qoladi; veb katta ekran (ommaviy tahrir, eksport) uchun kuchli.
7. **Bo'sh holatlar o'rgatadi**: yangi do'konda "Birinchi tovarni qo'shing / Excel'dan import qiling / kassani ulang"
   bosqichlari; demo do'kon (`backend/cmd/mockseed` mavjud, undan foydalanish mumkin) bilan sinab ko'rish.
8. **Eksport hamma jadvalda**: XLSX va PDF tugmasi bir joyda.
9. **Kassir ko'rmaydigan narsa veb rollarida ham yashirin**: tannarx/foyda faqat egasi va ruxsatli rolga.
10. **Tezlik**: ro'yxatlar keyset sahifalash bilan (server `X-Next-Cursor` allaqachon bor), filtr URL'da saqlanadi.

---

## 9. Ochiq savollar

- To'lov provayderi (Payme, Click, Uzum) va tariflar narxi — biznes qarori.
- Veb yozishlarini kassalar qachon oladi: hozir pull har 10 s; oflayn kassa uchun "oldi" belgisini qanday aniqlash
  (pull kursori serverda saqlanmasa, heartbeat'ga `last_pull_seq` qo'shish kerak **[TASDIQLANMADI: heartbeat payloadida bu
  maydon yo'q, kursor serverda saqlanishi tekshirilmadi]**).
- Soliq (fiskal) ma'lumotlari vebda tahrirlanishi kerakmi — `docs/research/pos-uzbekistan.md` va fiskal tadqiqot bilan birga hal qilinadi.
