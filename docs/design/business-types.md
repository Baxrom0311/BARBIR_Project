# Biznes turiga qarab POS (loyiha, kelishish uchun)

Holat: **tasdiqlangan**. 1-bosqich (poydevor) kodda: bitta ro'yxat `backend/internal/models/modules.go`, `desktop/src/modules.rs`, `mobile/lib/models/business_modules.dart`; serverda `shop_modules` (migratsiya 034), `GET/PUT /api/v1/shop/modules` va `/api/v1/admin/shops/{shop}/modules`; kassaga `business_modules` sinxron hodisasi. Kafe modullari (tables, kitchen, modifiers, recipes, waiter; kafe rejimida delivery ham) `cafe_features` kalitlaridan o'qiladi. Hech qachon saqlanmagan do'konda poydevorgacha bor bo'lgan modullar (oziq-ovqat to'plami) yoqiq, keyin qo'shilgan modullar (kiyim: variants, exchange, seasonal_discounts; qurilish: wholesale, delivery) o'chiq — ular faqat tur standarti yoki egasining yoqishi bilan yoqiladi (hech narsa yo'qolmaydi, oziq-ovqat do'koniga ta'sir yo'q).

3-bosqich (kiyim) kodda: `variants` (kassada `product_variants`, Ombor -> tovar "⋯" -> Variantlar: o'lcham x rang jadvali, har variantga shtrix-kod, narx, qoldiq va kirim; skanerda variant shtrix-kodi; serverda migratsiya 038, `GET /api/v1/products` da `variants`), `exchange` (Vozvrat oynasidagi ALMASHTIRISH: qaytadigan qatorlar + yangi tovar, bitta tranzaksiyada vozvrat + sotuv, umumiy `exchange_id`, X/Z da ko'rinadi; nasiya chekini almashtirib bo'lmaydi), `seasonal_discounts` (Ombor -> % Chegirmalar; kassa eng katta mos chegirmani qator chegirmasi qilib qo'llaydi va chekda yozadi). Sinxron hodisalar: `product_variant_upsert`, `discount_rule_upsert`; `sale` qatorlarida `variant_id`, `variant_label`, `discount_uzs`, `discount_name`, sotuvda `exchange_id`; `stock_intake` da `variant_id`.

4-bosqich (qurilish) kodda:
- **wholesale**: narx ro'yxatlari (Chakana = tovar narxi; "Ulgurji", "Usta" kabi nomli ro'yxatlar), ro'yxatda tovar narxi (bo'lmasa chakana narx) va miqdor narxlari ("N asosiy birlikdan X so'm", chekdagi jami miqdor bo'yicha; `chakana` ro'yxatida faqat miqdor narxlari), mijozga ro'yxat biriktirish. Kassada "Narx: ..." tugmasi: ro'yxat yoki mijoz tanlanadi, savat qayta narxlanadi va ustida ko'rsatkich chiqadi; chekda "Narx: Ulgurji" qatori. Narx checkout tranzaksiyasida qayta hisoblanadi (`desktop/src/wholesale.rs`). Sinxron: `price_list_upsert`, `product_price_upsert`, `customer_price_list` (oxirgi yozuv yutadi). Server: migratsiya 039, `GET /api/v1/price-lists`, `GET /api/v1/price-lists/{id}/prices`; telefon faqat ko'radi (Ombor > Narx ro'yxatlari).
- **delivery** (kafe emas): kafe yetkazish moduli do'kon rejimida ham ishlaydi (manzil, telefon, mo'ljal, narx, kuryer, holat, kuryer oladi). Kassada "+ Yetkazish" va "Ro'yxat" tugmalari; sotuv minimal `delivery` buyurtmasi sifatida yoziladi (stol va oshxonasiz), shuning uchun X/Z kuryer hisobi va sinxron o'zgarmaydi. Kafeda hamma narsa avvalgidek (`cafe_features`).

Narx qoidasi (variant + narx ro'yxati + mavsumiy chegirma birga yoqilganda): variantning o'z narxi asosiy narx (tovar `sale_price` o'rniga; variant qatori doim dona); tovar uchun narx ro'yxatida narx / miqdor narxi bo'lsa, u hamma variantga ustun (ro'yxat tovarni narxlaydi, o'lchamni emas; miqdor narxi tovarning barcha variantlari jamini sanaydi); mavsumiy chegirma shundan keyin qator summasidan olinadi. Vozvrat va almashtirishning vozvrat qismi asl chekning narx ro'yxati nomini saqlaydi; almashtirishdagi yangi tovar asl chek ro'yxati bo'yicha narxlanadi (ro'yxat o'chirilgan yoki modul o'chiq bo'lsa Chakana).

2-bosqich (veb) kodda: ro'yxatdan o'tgandan keyin `/kabinet/boshlash` ustasi (do'kon -> biznes turi -> modullar -> tarif -> kassani ulash), `web/src/lib/onboarding.ts`. Kabinet faqat yangi, sozlanmagan (kassa ham, savdo ham yo'q) do'konni ustaga yuboradi. `GET .../modules` javobida `chosen_type` (saqlangan tur, kafe ham) — `/ulash` shu turni oldindan tanlaydi.

## 1. G'oya
Ro'yxatdan o'tishda (veb, telefon yoki kassa) egasi biznes turini tanlaydi. Tizim shu turga mos **modullar to'plamini** yoqadi. Keyin egasi Sozlamalarda alohida modulni yoqib/o'chira oladi. Tarif ba'zi modullarni cheklaydi.

Bitta dastur, bitta `.exe`, bitta server: tur faqat qaysi ekran, tugma va maydon ko'rinishini belgilaydi. Alohida dasturlar yo'q.

## 2. Modullar
**Asos (har doim yoqiq):** sotuv, vozvrat, smena va Z-hisobot, kassirlar va PIN, tovarlar, kirim, ombor, hisobotlar, sinxron, telefon ilova, veb panel.

| Modul | Nima qo'shadi |
|---|---|
| `pack_units` | Blok/dona, qadoq shtrix-kodi, qadoq narxi |
| `weighed` | Kg/litr/metr, tarozi, vazn shtrix-kodi |
| `marking` | Asl Belgisi (DataMatrix), qayta sotishni bloklash |
| `nasiya` | Mijoz qarzi, eslatmalar |
| `suppliers_debt` | Ta'minotchi qarzi, to'lov muddati |
| `reorder` | Minimal/maksimal qoldiq, buyurtma ro'yxati |
| `price_tags` | Teg chop etish, narxi o'zgargan teglar |
| `expiry` | Partiya va yaroqlilik muddati, ogohlantirish |
| `variants` | O'lcham/rang (matritsa), har variantga shtrix-kod va qoldiq |
| `exchange` | Almashtirish (vozvrat + yangi sotuv bitta amalda) |
| `seasonal_discounts` | Kolleksiya/mavsum bo'yicha chegirma |
| `wholesale` | Ulgurji narx ro'yxati, mijozga narx guruhi |
| `delivery` | Yetkazib berish manzili va holati |
| `tables` | Stollar, ochiq hisob, hisobni bo'lish |
| `kitchen` | Oshxona printeri/ekrani, buyurtma holati |
| `modifiers` | Menyu qo'shimchalari (katta/kichik, sousiz) |
| `recipes` | Retsept bo'yicha xomashyo hisobdan chiqishi |
| `waiter` | Ofitsiant roli, xizmat haqi % |
| `serials` | Seriya/IMEI raqami, kafolat muddati |

## 3. Turlar va standart to'plamlar
| Tur | Yoqiladigan modullar |
|---|---|
| Oziq-ovqat va ichimlik | pack_units, weighed, marking, nasiya, suppliers_debt, reorder, price_tags, expiry |
| Kafe / fast-food | tables, kitchen, modifiers, recipes, waiter, weighed (ixtiyoriy) |
| Kiyim / poyabzal | variants, exchange, seasonal_discounts, price_tags, nasiya |
| Qurilish / xo'jalik | weighed (metr/kg), wholesale, nasiya, suppliers_debt, delivery, reorder |
| Keyingi bosqich | Dorixona (expiry, seriya, retsept), telefon/elektronika (serials, kafolat), kosmetika, go'sht/sabzavot (weighed) |

## 4. Texnik qaror
- **Manba:** serverdagi `tenants.business_type` va `tenant_modules` (modul, yoqiq/o'chiq, kim o'zgartirdi). Tarif cheklovi `plans.limits` da.
- **Kassaga yetkazish:** `modules_update` sinxron hodisasi + litsenziya javobida modullar ro'yxati. Kassa oflayn bo'lsa oxirgi ma'lum holat bilan ishlaydi.
- **Kassada:** `modules` jadvali; Slint'da `Modules` global (`Modules.variants` va h.k.), ekran va tugmalar shunga qarab ko'rinadi. Modul o'chirilsa ma'lumot o'chmaydi, faqat yashiriladi.
- **Telefon va veb:** shu ro'yxatga qarab menyu.
- **Ma'lumot modeli kengayishi:** `variants` (product_variants jadvali), `tables`/`kitchen` (orders, order_items holati), `serials` (sold_serials), `expiry` (batches muddati) — har biri alohida migratsiya, avvalgilarga ta'sirsiz.
- **Kafe:** hozirgi `v2-cafe` shoxobchasidagi ish shu modullar ichiga ko'chiriladi, alohida dastur bo'lmaydi.

## 5. Bosqichlar
1. **Poydevor:** turlar va modullar ro'yxati, serverda saqlash, kassaga yetkazish, hozirgi funksiyalarni modullarga bog'lash (oziq-ovqat — hozirgi holat).
2. **Ro'yxatdan o'tish:** tur tanlash (veb/telefon/kassa), Sozlamalar → Modullar.
3. **Kiyim:** variants, exchange, seasonal_discounts.
4. **Qurilish:** wholesale, delivery.
5. **Kafe:** v2-cafe'ni birlashtirish (tables, kitchen, modifiers, recipes, waiter).
6. **Keyingi turlar.**

## 6. Ochiq savollar
- Bir do'konda ikki tur aralash bo'lsa (masalan, oziq-ovqat + kafe)? Taklif: asosiy tur + qo'shimcha modullar.
- Qaysi modul qaysi tarifda?
- Kiyimda o'lcham jadvallari (S/M/L, 38–46) tayyor ro'yxatmi yoki egasi o'zi kiritadimi?
