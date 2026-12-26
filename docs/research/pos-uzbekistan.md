# O'zbekiston POS bozori: raqobatchilar, ehtiyojlar va yaxshilanishlar (2026-12-26)

Bu hujjat huquqiy maslahat emas. Manbalar internetdagi ochiq sahifalar; ko'pi yangilik saytlari va sotuvchilarning o'z sahifalari. Har bir da'vo quyidagicha belgilangan: **[T]** (sahifa o'qildi), **[Y]** (yangilik, reklama yoki qidiruv natijasi, mustaqil tasdiq yo'q), **[N]** (tasdiqlanmagan yoki topilmadi). WebFetch sahifalarni qisqartirib beradi, shuning uchun aniq raqam va sanalarni ishlatishdan oldin asl sahifada qayta tekshiring. Topilmagan narsa "mavjud emas" degani emas.

Loyiha ichidagi tegishli hujjatlar: `docs/legal/uz-legal-research-2026-12.md` (shaxsiy ma'lumotlar), `docs/audit/desktop-money-domain.md` (fiskal navbat kamchiliklari).

## 0. Bizning hozirgi holat (kod bo'yicha)

- `desktop/src/fiscal/` mavjud, lekin faqat `off` va `mock` provayderlar bor (`providers.rs: is_known_provider`). Haqiqiy Soliq/OFD integratsiyasi **yo'q**. Sayt va shartlarda fiskal da'vo qilmaslik kerak (huquqiy hujjatdagi qoida bilan mos).
- Auditda ma'lum: qaytarishlar (refund) fiskallanmaydi, fiskal navbat sotuv tranzaksiyasi ichida emas.
- Bor: kassir PIN, smena, X/Z, shtrix-kod va DataMatrix, blok/dona, kg/litr, kirim va ta'minotchi qarzi, nasiya, AI yordamchi, TSPL yorliqlar, Telegram bot, Flutter ilova.

## 1. Raqobatchilar jadvali

| Mahsulot | Nima | Narx (ochiq bo'lsa) | Kuchli tomoni | Zaif tomoni / bizga imkoniyat | Manba |
|---|---|---|---|---|---|
| **Billz** | Bulutli chakana savdo platformasi (kiyim, oziq-ovqat, kosmetika va h.k.), kompyuter/planshet/telefon | Lite 99 000 so'm/oy (3 foydalanuvchi, 50 mahsulot, 500 mijoz); Start 299 000; Advanced 499 000; Pro 999 000; qo'shimcha filial +179 000; yillik to'lovda 20% chegirma; 7 kun bepul [T] | Katta ulush (4 000+ biznes, oyiga 1,5 mln tranzaksiya [Y]); TBC Bank hamkorligi; sozlash va o'qitish xizmati; mijozlar, sodiqlik, SMS; Telegram bot orqali hisobot | Internet uzilganda ishlashi sahifada ko'rsatilmagan [N]. Fiskal va marking integratsiyasi bosh sahifada ko'rsatilmagan [N]. Oylik obuna doimiy xarajat | https://billz.io , https://billz.io/prices , https://digitalbusiness.kz/2025-06-27/billz-i-tbc-bank-group-zaklyuchili-strategicheskoe-partnerstvo-v-uzbekistane/ |
| **Poster** (+ Multikassa) | Asosan kafe/restoran POS; Multikassa orqali O'zbekiston virtual kassasi | Multikassa: $28 bir martalik ulanish, $8/oy xizmat, $5/oy Poster integratsiyasi (Poster tarifi alohida, topilmadi [N]) [T] | Fiskal chek avtomatik; smena ochish/yopish (Z); IKPU va qadoq kodini tasnif.soliq.uz dan tanlash; sotuv va qaytarish | Umumiy/kafe yo'nalishida; nasiya, blok/dona, DataMatrix haqida ma'lumot topilmadi [N] | https://joinposter.com/en/applications/multikassa |
| **Paloma POS 2** | POS (asosan umumiy ovqatlanish) | Narx topilmadi [N] | Hujjatida UzKassa (bulut) va EposKassa orqali avtomatik fiskallash; yuborilmagan cheklarni ~10 daqiqada qayta yuborish; fiskallanmagan chek smena yopishni bloklaydi | Har mahsulotga IKPU (MXIK) va qadoq kodi shart, aks holda chek butunlay rad etiladi [T] | https://dashboard.palomapos.com/docs/en/pos-v2/fiscalization-uz |
| **iiko** | Restoran POS/ERP (RF kelib chiqishli) | Narx topilmadi [N] | ~1 000 restoran O'zbekistonda (2023) [Y]; Uzum Tezkor bilan hamkorlik | Restoranga yo'naltirilgan; kichik oziq-ovqat do'koni uchun mo'ljallanmagan. Diler reklamasi marking haqida gapiradi, mustaqil tasdiq yo'q [Y] | https://www.spot.uz/ru/2023/08/07/uzum/ , https://the-tech.kz/uzum-tezkor-i-iiko-obyavili-o-strategicheskom-partnerstve-v-uzbekistane/ |
| **Smartup** | Distribyutsiya / dala savdosi (SFA) va ERP | Narx topilmadi [N] | Distribyutor, agent, ombor uchun | Homiylik maqolasiga ko'ra asosan SFA, kichik do'kon kassasi emas [Y]. Bevosita raqobat kam | https://www.spot.uz/ru/2026/06/29/smartup/ |
| **E-POS Systems** (Cashdesk/Mobile/API) | Mahalliy kassa dasturi va fiskallash | Narx ochiq emas [T] | Mahalliy, tez ulanish va 15 daqiqada javob deb da'vo qiladi [T, o'z sayti] | Buxgalter.uz ga ko'ra virtual kassa 2026-10-30 da Davlat reyestridan chiqarilgan, ЦТО ham 2026-11-07 xabariga ko'ra; almashtirish muddati 2026-11-14 [Y]. Tartibga solish xavfining aniq misoli | https://buxgalter.uz/publish/doc/text218134_v_kakoy_srok_nujno_zamenit_kassu_esli_ee_isklyuchili_iz_gosreestra , https://epos.uz/en/about |
| **Rahmat virtual kassa** | Chakana uchun virtual kassa | Narx topilmadi [N] | Reyestrdagi holati tasdiqlanmagan [N] | Foydalanuvchi qo'llanmasi bor | https://rhmt.uz/upload/Руководство_пользователя_Rahmat_Виртуальная_касса.pdf |
| **Set Retail** | Chakana kassa dasturi | Narx topilmadi [N] | Bitta qidiruv natijasi reyestrga kiritilgan deydi, tasdiqlay olmadim [N] | Holatni soliq.uz / ofd.uz reyestrida tekshirish kerak | (qidiruv natijalari, ishonchli emas) |
| **Octopos, Zifra POS, Idokon, Daftar** | Mahalliy kichik POS/hisob ilovalari | Octopos "1 oy bepul" (OLX e'lon) [N]; qolganlari topilmadi | Zifra: foyda/zarar hisoboti, SMS/Telegram tarqatma; Idokon: kichik oziq-ovqat do'konlari; Daftar: bepul savdo/qoldiq ilovasi (vendor sahifalari) [N] | Mustaqil sharh yo'q; funksiyalar tasdiqlanmagan | https://glotr.uz/showcase/zifra-by-inware-39502/ , https://apps.apple.com/lb/app/daftar-uz/id6471007895 |
| **CDTI + UZCARD "Доступный терминал"** | Bank POS terminal + onlayn-KKM paketi | P10 terminal 990 ming so'm; majburiy boshlang'ich paket jami 1,69 mln so'm (3 oylik "Start" tarif va onlayn-KKM sozlash kiradi); reklama [Y] | Arzon terminal va kassa bir paketda; Smart Business dasturi EDO va marking bilan | Terminal uskunasi; to'liq ombor va nasiya hisobi emas | https://www.spot.uz/ru/2026/02/12/cdti/ |
| **1C Retail, MoySklad, Odoo, Ekomkassa** | RF/global | **Bu tadqiqotda o'rganilmadi.** O'zbekiston lokalizatsiyasi, narxi va fiskal holati aniqlanmadi [N] | Dilerlar 1C integratsiyasini taklif qiladi [Y] | — | — |

Narx taqqoslash: Billz Start 299 000 so'm/oy (yiliga ~3,6 mln so'm). Poster+Multikassa fiskal xarajati ($8 + $5 oyiga) Poster tarifidan alohida. Bizning narx modelini egasi bilan belgilash kerak (4-bo'lim).

## 2. O'zbek do'konlariga kerak, global POS'larda yo'q yoki zaif narsalar

Quyidagilar topilgan manbalarga va loyiha tajribasiga tayanadi; do'kon egasi bilan tasdiqlash kerak.

1. **Fiskal chek (Soliq/OFD)**: naqd pul qabul qiluvchi tadbirkorlar Davlat reyestridagi onlayn-KKM yoki virtual kassaga o'tishi shart; reyestrda bo'lmagan kassa ishlatilmaydi; cheklarda MXIK/IKPU kodi bo'lishi kerak [Y: qidiruv natijasi, asos: https://lex.uz/acts/4603329 , matnni o'zim to'liq o'qimadim]. Mos kelmaydigan kassa uchun jarima 20 mln so'm (Soliq kodeksi 221-modda 4-qism) [Y: buxgalter.uz].
2. **UzQR**: 2026-07-01 dan savdo va xizmat korxonalari uchun majburiy, savdogar komissiyasi 0,65%, operator MUNIS (Markaziy bank) [Y: kun.uz]. Markaziy bank boshqa xizmat QR'larini olib tashlash talab qilinmagan deydi, spot.uz esa bosim haqida yozadi: vaziyat noaniq [Y].
3. **Asl Belgisi (raqamli markirovka)**: ichimliklar agregatsiyasi 2026-04-01 dan 2027-04-01 ga ko'chirilgan; UzBev 2026-12-23 da ichimliklarni ro'yxatdan chiqarishni so'ragan; chakana sotuvchining skanerlash majburiyati bu maqolada aniq yozilmagan [T: kun.uz]. Sotuvchi kodni skanerlaganda tizim avtomatik tekshiradi, 2026-03-01 dan muddati o'tgan tovar savdosi cheklanadi [Y: gov.uz/uza.uz]. Bizning `sold_markings` UNIQUE tekshiruvi faqat offline ichki himoya; rasmiy onlayn tekshiruv alohida masala.
4. **Nasiya va blok/dona**: global POS'lar nasiya (qarz daftari) va blok/dona hisobini kam qo'llaydi degan umumiy taxmin; har bir raqobatchi tekshirilmagan [N].
5. **Offline-first**: kichik shaharlarda internet uzilishi odatiy; bulutli POS'lar (masalan Billz) uchun offline holati sahifalarida ko'rsatilmagan [N].
6. **Uzcard/Humo/Payme/Click/Uzum**: to'lov usuli bo'yicha fiskal turini (naqd/karta/fiskallamaslik) ajratish (Paloma misolida har to'lov turi shunday bog'lanadi [T]).
7. **Telegram**: aholining 70%+ ishlatadi [Y: trade.gov]; Billz va Poster ham Telegram hisobot botlariga ega. Bot "bo'lishi shart" funksiya, farqlovchi emas.
8. **O'zbekcha interfeys va tez mahalliy qo'llab-quvvatlash**, o'rnatish va o'qitish (Billz bunday xizmat beradi [T]).
9. **Tarozi**: CAS CL5000 (printerli) va Massa-K TB-S-60.2-A3 (Toshkentda ~7 mln so'm) sotuvchilar tomonidan Atol/Frontol/1C bilan ishlashi aytilgan; boshqa kassa dasturi uchun drayver kerak bo'lishi mumkin [Y: prom.uz, glotr.uz].

## 3. 15 ta aniq yaxshilanish (qiymat/mehnat bo'yicha tartiblangan)

Mehnat: S = bir necha kun, M = 1-3 hafta, L = 1 oy+ (taxminiy). Barcha build va testlar faqat GitHub CI orqali (xotira: lokal build yo'q).

| # | Yaxshilanish | Arxitekturaga bog'lanishi | Mehnat | Huquqiy / xavf |
|---|---|---|---|---|
| 1 | **Fiskal navbatni to'g'rilash** (audit №11): `fiscal_receipts` ni sotuv/qaytarish tranzaksiyasi ichiga olish, qaytarish cheki turi, qaytarilgan sotuvni yubormaslik | `desktop/src/fiscal/queue.rs`, `db/sales`, `view/receipt.rs` | M | Haqiqiy provayderdan oldin shart. Xato: soliq organida sotuv bor, qaytarish yo'q |
| 2 | **Birinchi haqiqiy virtual kassa provayderi** (Multikassa / UzKassa / boshqa reyestrdagi) | `FiscalProvider` adapteri (`providers.rs`, hozir faqat mock), `FiscalConfig`, `requires_mxik()` | L | Eng katta qiymat va eng katta xavf: faqat reyestrdagi vositalar ruxsat; E-POS 2026-10 da chiqarildi [Y]. Shartnoma, API hujjati, narx noma'lum [N]. Jarima 20 mln so'm [Y]. **Egasi bilan hal qilinsin** |
| 3 | **MXIK/IKPU va qadoq kodi** mahsulotda (tasnif.soliq.uz qidiruvi) | `products` migratsiya, sync DTO (Rust + Go + Flutter), mahsulot tahrir ekrani; AI yordamchi nomdan MXIK taklif qilsin (egasi tasdiqlaydi) | M | Noto'g'ri kod bo'lsa chek rad etiladi (Paloma misoli [T]) |
| 4 | **UzQR to'lov turi** (kassada tugma, X/Z da alohida ustun) | `view/pay_entry.rs`, to'lov turlari, `shift_report.rs` | S (qo'lda tasdiq) / L (API) | UzQR majburiy [Y]; texnik integratsiya hujjati topilmadi [N]. Boshida faqat to'lov turi sifatida |
| 5 | **To'lov turi bo'yicha fiskal xaritalash** (Naqd / Karta / Fiskallamaslik) va aralash to'lov qoidasi | `FiscalConfig`, `fiscal/queue.rs` | S | Bir chekda fiskal va nofiskal to'lov aralashmasi mumkin emas (Paloma misoli [T]); provayderdan tekshirish |
| 6 | **Smena yopishda fiskallanmagan cheklar nazorati** va ~10 daqiqada qayta urinish | `timers.rs`, `fiscal/queue.rs`, Z-report | S | Faqat #2 dan keyin; offline paytda cheklar navbatda turadi |
| 7 | **Asl Belgisi onlayn tekshiruv** (haqiqiy / sotilmagan / muddati o'tmagan) lokal `sold_markings` bilan birga | `hardware/scanner.rs` GS1 parser, backend proksi | L | Operator (CRPT Turon) API shartlari noma'lum [N]; ichimlik qoidalari o'zgarib turibdi (UzBev lobbisi) [T]. Sozlamada **ixtiyoriy** bo'lsin; offline'da sotuvni to'xtatmasin |
| 8 | **Yaroqlilik muddati bo'yicha ogohlantirish** (partiya muddati, bot `/muddat`) | `db/intake.rs` partiyalari, `backend/internal/telegram` | M | Muddati o'tgan tovar savdosi cheklanadi [Y]; shuning uchun qiymati oshdi |
| 9 | **Tarozi integratsiyasi** (COM/RS-232 vazn o'qish, vazn prefiksli EAN-13 yorlig'i) | `weight.rs`, `scanner.rs` (`serialport`), TSPL yorliq | M | Protokol modelga bog'liq (CAS, Massa-K); modelni egasi aytsin |
| 10 | **Telegram hisobotlarida mijoz ma'lumotini kamaytirish** (faqat summa/soni) va tungi qisqa hisobot | `backend/internal/telegram` (`/bugun`, `/kam`, `/qarz`) | S | `docs/legal` tavsiyasi: bot xabarlariga mijoz ismi/telefonini qo'ymaslik |
| 11 | **Boshqa tizimdan import** (mahsulot, qoldiq, mijoz qarzi CSV/Excel) | desktop import ekrani, backend | M | Billz sozlash va o'qitish beradi [T]; o'tish to'sig'ini kamaytiradi. Mijoz o'z ma'lumotini eksport qilish huquqiga ega bo'lishi kerak |
| 12 | **Nasiya eslatmasi** (SMS/Telegram) | `callbacks/nasiya.rs`, backend scheduler | M | Shaxsiy ma'lumot: mijoz roziligi; SMS provayder narxi noma'lum [N] |
| 13 | **Mijoz displeyi / ikkinchi ekran** (jami, chegirma) | Slint ikkinchi oyna | M | Monoblokda ikkinchi chiqish bor-yo'qligi tekshirilmagan [N] |
| 14 | **Chekda fiskal QR / belgi** chop etish (ESC/POS va TSPL) | `view/receipt.rs`, `hardware/printer.rs`, `tspl_receipt.rs` | S (provayderdan keyin) | Chekda tekshiruv QR bo'lmasa xaridor cashback olishda qiynaladi (cashback to'lovlari 2025 yilda 15 trln so'mdan oshgan [Y: kun.uz]) |
| 15 | **Diagnostika holati egasiga**: printer, sinxron, litsenziya holatini telefon ilovasi/botda ko'rsatish | `diagnostics.rs`, `mobile`, backend | S | Past xavf |

Tartib mantig'i: 1 va 3 fiskal asos; 2 eng katta qiymat, lekin eng katta noaniqlik; 4-6 to'lov va fiskal qo'shimchalar; 7-8 marking va muddat; 9 tarozi; 10-15 qulaylik.

## 4. Egasi bilan tekshirilishi kerak

1. **Fiskalga majburmi?** Yuridik shakl (YaTT/MChJ), soliq rejimi, naqd pul qabuli, hozirgi kassa (bor-yo'qligi, reyestrdagi nomi va ЦТО).
2. **Qaysi virtual kassa?** Faqat soliq.uz / ofd.uz dagi joriy reyestrdan tanlash (E-POS misoli), narxi va API hujjati.
3. **UzQR va Payme / Click / Uzum**: do'konda qaysi QR va terminallar bor, komissiyalar, pul qaysi hisobga tushadi, kassada tasdiq qanday ko'riladi. Payme Business kassalari faqat yuridik shaxslar va YaTT uchun, Click uchun Shop API Prepare/Complete talab qilinadi [T: payme, click bosh sahifalari]; ikkalasining POS/QR API hujjatlarini topa olmadim [N].
4. **Marking**: do'konda DataMatrix li ichimliklar nechta, hozir skanerlash majburiymi (soliq xizmati yoki CRPT Turon'dan to'g'ri javob), 2D skaner modeli.
5. **Tarozi**: modeli, RS-232 yoki USB, shtrix-kod formati (vazn prefiksi), yorliq chop etadimi.
6. **Uskuna**: monoblokda ikkinchi ekran porti, kassa tortmasi, printer modeli (xotira: XP-Q371U to'g'ridan-to'g'ri USB + TSPL).
7. **Narx modeli**: Billz 99 000 - 999 000 so'm/oy bilan taqqoslab bir martalik yoki oylik; foydalanuvchi va filial soni.
8. **Telegram**: egasi har kuni qaysi hisobotlarni ko'radi, mijoz qarzlari ism bilan kelishiga rozimi.
9. **Nasiya eslatmasi**: kanal (SMS / Telegram / qo'ng'iroq) va mijoz roziligi.
10. **CI**: GitHub Actions billing chegarasi (xotira) build'larni to'xtatishi mumkin.

## 5. Ishonchlilik haqida

- Topilmadi: Smartup, iiko, Poster, Paloma, Zifra narxlari; Payme / Click / Uzum rasmiy POS va QR API hujjatlari; 1C / MoySklad / Odoo / Ekomkassa lokalizatsiyasi; UzQR texnik integratsiyasi; mijoz displeyi bozori; Telegram bot foydalanishi bo'yicha mustaqil statistika.
- Billz narxlari rasmiy sahifadan [T], lekin o'zgarishi mumkin va funksiyalar jadvali ko'rinmagan.
- Reyestrdan chiqarish sanalari buxgalter.uz maqolasidan; soliq.uz rasmiy xabari bilan tasdiqlang. gov.uz qidiruv natijalari to'liq o'qilmagan.
- Qidiruvlarda egasining shaxsiy ma'lumoti ishlatilmagan.

## Manbalar

- Billz: https://billz.io , https://billz.io/prices , https://digitalbusiness.kz/2025-06-27/billz-i-tbc-bank-group-zaklyuchili-strategicheskoe-partnerstvo-v-uzbekistane/
- Poster Multikassa: https://joinposter.com/en/applications/multikassa ; Jarvis bot: https://joinposter.com/en/applications/jarvis-bot
- Paloma POS fiskallash: https://dashboard.palomapos.com/docs/en/pos-v2/fiscalization-uz
- E-POS: https://epos.uz/en/about ; reyestrdan chiqarish: https://buxgalter.uz/publish/doc/text218134_v_kakoy_srok_nujno_zamenit_kassu_esli_ee_isklyuchili_iz_gosreestra
- Onlayn-KKM reyestri va qoidalar: https://gov.uz/ru/soliq/news/view/159141 , https://lex.uz/acts/4603329
- UzQR: https://kun.uz/en/news/2026/06/23/uzbekistan-rolls-out-mandatory-qr-payment-system-charging-merchants-on-each-transaction-a21a28 , https://www.spot.uz/ru/2026/07/03/mandatory-single-qr/ , https://www.kun.uz/ru/news/2026/07/03/tsb-s-poyavleniyem-uzqr-predprinimateli-ne-obyazany-ubirat-qr-kody-drugix-servisov-32c9cc
- Asl Belgisi: https://kun.uz/en/news/2026/12/23/uzbev-urges-government-to-exempt-bottled-water-and-beverages-from-mandatory-digital-labeling-66095 , https://kun.uz/en/news/2026/05/20/government-delays-mandatory-aggregation-system-for-drinks-after-industry-pushback , https://gov.uz/ru/soliq/activity_page/raqamli-markirovka
- Payme Business: https://developer.help.paycom.uz/en ; Click: https://docs.click.uz
- Bank paketi (reklama): https://www.spot.uz/ru/2026/02/12/cdti/
- iiko / Smartup: https://www.spot.uz/ru/2023/08/07/uzum/ , https://www.spot.uz/ru/2026/06/29/smartup/
- Tarozilar: https://www.prom.uz/ads/tb-s-602-a3-vesy-tovarnye/ , https://www.prom.uz/uz/ads/vesy-torgovye-cl5000-s-printerom-cas/ , https://glotr.uz/vesi-tovarnie-massa-tb-s-602-a3-p-967621/
- Telegram foydalanishi: https://www.trade.gov/country-commercial-guides/uzbekistan-ecommerce
