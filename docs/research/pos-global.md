# Jahon POS mahsulotlari tahlili va Bari Biz! uchun takliflar

Sana: 2026-12-26. Usul: ochiq veb-qidiruv (standart rejim), manbalar sifatida asosan mahsulotlarning o'z marketing va yordam sahifalari.
Ogohlantirish: marketing sahifalari da'voni bo'rttirishi mumkin; tariflar va funksiyalar mintaqaga qarab farq qiladi. "Tasdiqlanmadi" deb belgilangan joylar qidiruvda aniq javob topilmagan joylardir (bu "yo'q" degani emas). Bari Biz! kodi chuqur o'qilmadi (faqat README va audit umumiy ko'rildi), shuning uchun "bizda bor/yo'q" taxminlari tekshirilishi kerak.

## 1. Mahsulotlar bo'yicha jadval

| Mahsulot | Oflayn rejim | Sodiqlik (loyalty) | Zaxira ogohlantirish / qayta buyurtma | Ta'minotchiga buyurtma (PO) | Ko'p do'kon | Boshqa e'tiborli narsalar |
|---|---|---|---|---|---|---|
| Square | Faqat karta to'lovlari oflayn; 24 soat ichida o'tmasa muddati tugaydi, xavf sotuvchida | POSdan ro'yxatga olish/sarflash; oflayn ishlashi tasdiqlanmadi | Kunlik email dayjest, chegaradan pasayganda ogohlantirish | PO va ta'minotchi profillari bor | Bor | Karta-on-file |
| Loyverse | Tasdiqlanmadi (qidiruvda aniq chiqmadi) | Bor | Bepul tarifda past qoldiq xabarnomasi | Pullik "Advanced Inventory": PO, qabul, ta'minotchi; PO ni ta'minotchining past qoldiq tovarlari bilan avto-to'ldirish | Bor | Kassa harakatlari (pay-in/pay-out), kutilgan naqd, smena yopishda solishtirish; kassa tortmasi, printer, skaner |
| Shopify POS | Tasdiqlanmadi | Bor (Shop ilovasi bilan raqamli chek) | AI yordamchi sotuv tezligi va mavsumga qarab qayta buyurtma taklif qiladi (mintaqaga bog'liq) | Inventar moduli orqali (batafsil tasdiqlanmadi) | Bor | Qaytarish/almashtirish istalgan joydan, raqamli yoki bosma chek tanlovi |
| Lightspeed Retail (Vend o'rniga) | Faqat to'lovlar oflayn aniq; to'liq oflayn tasdiqlanmadi | Ichki ball tizimi, marketing avtomatlashtirish pullik | Har tovarga reorder point va kerakli daraja, "Reorder List", talab prognozi | PO, master order (hamma do'kon talabini yig'ib ta'minotchi bo'yicha bo'lish), transfer | Kuchli | Ko'p joyga buyurtma beta-bosqichda |
| Toast (retail) | Naqd va karta ishlaydi; sovg'a kartasi/sodiqlik sarfi ishlamaydi; qurilmalar bir-birining buyurtmasini ko'rmaydi (asosan restoran hujjatiga ko'ra) | Ball dasturi, sovg'a kartalari | Real vaqt qoldig'i | Ta'minotchi hisob-fakturasini AI bilan skanerlab qabul qilish | Tasdiqlanmadi | Restoran yo'nalishi kuchli |
| Odoo POS | Sessiyani oflayn yopish mumkin | Asosan uchinchi tomon modullari | Bu qidiruvda aniq emas | Bu qidiruvda aniq emas | Bor | Tarozi ("To Weigh With Scale"), mijoz displeyi, elektron narx belgilari |
| Clover | Oflayn to'lovlar, menejer limiti bilan (qisman uchinchi manba) | Tasdiqlanmadi | Real vaqt qoldig'i va past qoldiq ogohlantirishi | Tasdiqlanmadi | Bor | Mijoz displeyi (Station Duo), kassa yozuvlarini sana/xodim/sabab/buyurtma bo'yicha filtrlash, kassa tortmasi |
| Zoho (Inventory/POS) | Tasdiqlanmadi | Tasdiqlanmadi | Reorder point: tarixiy talab va xavfsizlik zaxirasiga qarab; chegaraga yetganda xabar | PO qo'lda yaratiladi; forumda avtomatik min-max PO so'ralgan, ya'ni hali yo'q | Bor | Zoho POS aniq imkoniyatlari tasdiqlanmadi |

## 2. Umumiy tendensiyalar (2026)

- Oflayn rejim asosan to'lov qatlamida cheklangan (Square, Toast, Lightspeed): oflayn paytda sodiqlik sarfi, sovg'a kartasi ishlamasligi mumkin. Bizning to'liq oflayn-birinchi arxitektura (SQLite + outbox) bu yerda haqiqiy ustunlik.
- Prognozlash: pol qiymatiga asoslangan qayta buyurtmadan sotuv tarixi/mavsumga asoslangan tavsiyaga o'tish (vendor bloglari; "37% kamayish" kabi raqamlar birlamchi manbasiz, ishonmang).
- Ta'minotchi hisob-fakturasini skanerlab kirim qilish (Toast).
- Raqamli chek (Shopify, Toast).
- Qurilmalar: mijoz displeyi, tarozi, elektron narx belgilari (Odoo, Clover).

## 3. 15 ta tavsiya (qiymat/harajat bo'yicha tartiblangan)

Harajat: S = bir necha kun, M = 1-3 hafta, L = bir oydan ko'p. Xavf: past / o'rta / yuqori.

1. **Min/max qoldiq va "Buyurtma ro'yxati".** Nima: har tovarga minimal va maksimal qoldiq (dona), ro'yxat "yetishmaydi: N blok". Nega: Lightspeed, Zoho, Loyverse'da standart; kichik do'konning asosiy og'rig'i. Arxitektura: `products` ga min_qty (sinxron DTO), serverda so'rov, `/kam` Telegram buyrug'i bor, mobil/desktopda ekran; blok hisobi mavjud pack_qty bilan. Harajat: S. Xavf: past (eski kassalar yangi maydonni e'tiborsiz qoldirishi kerak).
2. **Ta'minotchi bo'yicha guruhlangan buyurtma loyihasi (PO draft), matn/Telegram orqali yuborish.** Nega: Loyverse past qoldiqni avto-to'ldiradi; bizda kirim va ta'minotchi qarzi bor, PO zanjirni yopadi. Arxitektura: PO jadvali (UUID v7, outbox hodisasi), kirimda PO bilan solishtirish. Harajat: M. Xavf: o'rta (yangi hodisa turi sinxron protokolni kengaytiradi; auditdagi noma'lum hodisa turi qoidasiga e'tibor).
3. **Qaytarish oqimini mustahkamlash (chekka bog'liq, sabab kodi, kim tasdiqladi).** Nega: Shopify qaytarish/almashtirishni inventarga avtomatik yozadi, Clover xodim/sabab bo'yicha kuzatadi; auditda vozvrat bo'linishi ochiq muammo. Arxitektura: `complete_sale`/outbox, to'lov turiga mos qaytarish (nasiya/karta/naqd). Harajat: M. Xavf: o'rta (pul mantig'i, testlar shart).
4. **Kassa tortmasi solishtirish: kirim/chiqim sabab bilan, Z-hisobotda farq.** Nega: Loyverse/Clover'da sabab kodli kassa harakatlari; `expected_cash` invariantini aniq qiladi. Arxitektura: shift jadvali, X/Z hisobot bor; sabab kodlari va limit qo'shiladi. Harajat: S-M. Xavf: past.
5. **Hisob-fakturani rasm/skaner bilan kirimga o'qish (AI).** Nega: Toast shunday qiladi; qo'lda kirim vaqt oladi. Arxitektura: AI yordamchi serveri + mobil kamera; natija faqat qoralama, foydalanuvchi tasdiqlaydi. Harajat: L. Xavf: yuqori (OCR xatosi; majburiy ko'rib chiqish).
6. **Raqamli chek Telegram orqali (mijoz ixtiyoriy ulanadi).** Nega: Shopify/Toast raqamli chek; qog'oz tejaladi. Arxitektura: server Telegram boti bor; mijoz QR orqali botga ulanadi, sotuv sinxronlangach chek yuboriladi. Harajat: M. Xavf: yuqori (2022 yilda Soliq qo'mitasi QR/Telegram to'lovlarini fiskallashtirishni talab qilgan; Telegram nusxa rasmiy fiskal chek o'rnini bosmaydi; mijoz ma'lumotlari maxfiyligi). Faqat "ma'lumot uchun nusxa" sifatida; avval `docs/` dagi fiskal tadqiqot bilan solishtiring.
7. **Sodiqlik: oddiy ball/keshbek, telefon raqami bo'yicha.** Nega: Square, Lightspeed, Toast'da bor; Payme/Click keshbeki mijozni o'rgatgan. Arxitektura: customers jadvali (nasiya uchun bor), ball hodisalari outbox orqali. Oflayn ball sarfi xavfli (Toast'da oflayn sarf ishlamaydi): mahalliy balansga limit qo'yib, sinxronda tuzatish. Harajat: M-L. Xavf: o'rta (suiiste'mol, bir mijoz ikki kassada).
8. **Past qoldiq va "o'lik tovar" kunlik dayjesti (bot).** Nega: Square kunlik email dayjest yuboradi. Arxitektura: `/kam` bor, jadvalli yuborish va "N kun sotilmagan" (analytics dead stock bor). Harajat: S. Xavf: past.
9. **Sotuv tezligi asosida sodda prognoz ("N kunga yetadi").** Nega: Lightspeed talab prognozi, Shopify tavsiyasi. Arxitektura: oxirgi 28 kun o'rtacha kunlik sotuv (serverda SQL); AI shart emas. Harajat: M. Xavf: past-o'rta (mavsumiy tebranish; faqat tavsiya).
10. **Mijoz displeyi (ikkinchi ekran).** Nega: Odoo, Clover. Arxitektura: Slint ikkinchi oyna; monoblokda ikkinchi ekran bo'lmasligi mumkin. Harajat: M. Xavf: o'rta (apparat noaniq; past ustuvorlik).
11. **Tarozi integratsiyasi (kg/litr).** Nega: Odoo "to weigh". Arxitektura: serial/USB-COM skaner uchun bor; avval og'irlik shtrix-kodi (prefiksli EAN-13) variantini qo'llab-quvvatlash, keyin tarozi protokoli. Harajat: S (shtrix-kod) / M (tarozi). Xavf: o'rta (har model alohida, sinov uskunasi kerak).
12. **Ko'p do'kon/filial ko'rinishi va tovar ko'chirish (transfer).** Nega: Lightspeed master order va transfer. Arxitektura: server tenant bor; do'kon ID, transfer hodisasi. Hozir kichik do'kon uchun talab kam. Harajat: L. Xavf: yuqori (sinxron modelga chuqur ta'sir).
13. **Narx belgilari: narx o'zgarganda "qayta chop etish ro'yxati" (TSPL).** Nega: Odoo elektron narx belgilarining arzon varianti. Arxitektura: narx o'zgarishida "yorliq kerak" bayrog'i; TSPL chop etish bor. Harajat: S-M. Xavf: past.
14. **Egasi uchun anomaliya ogohlantirishlari (katta chegirma, ko'p vozvrat, kassa farqi).** Nega: xodim nazorati kichik do'konda muhim; Clover kassa yozuvlarini xodim/sabab bo'yicha filtrlaydi. Arxitektura: mobil dashbord bor; qoidalar serverda. Harajat: M. Xavf: past.
15. **Ko'rinadigan sinxron holati va oflayn-xavfli amallar siyosati.** Nega: raqobatchilarda oflayn cheklangan; bizniki ustunlik, ammo "yuborilmagan hodisalar" ekrani va oflayn-xavfli amallar (ball sarfi, sovg'a karta) uchun aniq siyosat kerak. Arxitektura: outbox holat ekrani (auditda ham so'ralgan). Harajat: S-M. Xavf: past.

## 4. Tavsiya etilgan tartib

Birinchi navbat: 1, 8, 4, 3, 13, 15 (arzon, mavjud arxitekturaga mos, xavfi past). Ikkinchi: 2, 9, 14, 11 (shtrix-kod varianti). Uchinchi (yuqori xavf yoki katta hajm): 7, 6, 5, 10, 12.

## 5. Noaniqliklar

- Bizda qaysi funksiya allaqachon borligi kod bo'yicha to'liq tekshirilmadi.
- Raqobatchilar oflayn xatti-harakati ko'proq to'lov qatlamiga oid; to'liq POS oflayn imkoniyatlari bir necha mahsulotda tasdiqlanmadi.
- O'zbekiston fiskal talablari bu hujjatda faqat 2022 yilgi yangilik asosida; amaldagi qoida uchun mavjud fiskal tadqiqotni va yuristni ko'ring.
- Narxlar (masalan, Loyverse Advanced Inventory 25 USD yoki EUR) manbalarda farq qiladi.

## 6. Manbalar

- Square: https://squareup.com/us/en/point-of-sale/features , https://squareup.com/us/en/retail/capabilities , https://squareup.com/us/en/point-of-sale/features/multi-store
- Loyverse: https://loyverse.com/features , https://loyverse.com/advanced-inventory , https://www.merchantmaverick.com/reviews/loyverse-review/
- Shopify POS: https://www.shopify.com/pos/features , https://www.shopify.com/bg/pos/pos-inventory-system , https://www.shopify.com/nz/blog/returns-and-exchanges-customer-view
- Lightspeed: https://retail-support.lightspeedhq.com/hc/articles/115000271633 , https://retail-support.lightspeedhq.com/hc/articles/229130388 , https://retail-support.lightspeedhq.com/hc/articles/9865730296603 , https://retail-support.lightspeedhq.com/hc/articles/16090664795035 , https://x-series-support.lightspeedhq.com/hc/en-us/articles/26938769612059-June-product-updates , https://www.lightspeedhq.com/pos/retail/loyalty/
- Vend: https://lightspeedhq.com/vend , https://www.merchantmaverick.com/reviews/vend-review/
- Toast: https://doc.toasttab.com/doc/platformguide/platformOfflinePaymentsOverview.html , https://doc.toasttab.com/doc/platformguide/platformOfflineModeLocalSync.html , https://pos.toasttab.com/retail-pos/liquor-store
- Odoo: https://www.odoo.com/documentation/18.0/applications/sales/point_of_sale/pos_hardware.html , https://odoo.com/app/point-of-sale-restaurant-features
- Clover: https://www.clover.com/pos-solutions/convenience-store , https://docs.clover.com/dev/docs/clover-device-configurations , https://www.expertmarket.com/pos/clover-review
- Zoho: https://www.zoho.com/inventory/kb/items/item-reorder.html , https://www.zoho.com/en-in/erp/help/inventory/replenishments.html
- Tendensiyalar: https://pos.toasttab.com/blog/on-the-line/ai-in-the-retail-industry , https://hostmerchantservices.com/2025/11/pos-trends/ , https://sumup.com/en-gb/running-business/management/pos-trends-to-watch-in-2026-and-beyond , https://www.ginesys.in/index.php/blog/top-retail-and-pos-trends-small-and-medium-sized-business
- O'zbekiston: https://kun.uz/en/news/2022/11/01/peoples-ability-to-make-payments-via-qr-code-limited-due-to-new-requirement-of-stc , https://click.uz/en/service-my-receipts , https://api.uzcard.uz/en/?p=21803
