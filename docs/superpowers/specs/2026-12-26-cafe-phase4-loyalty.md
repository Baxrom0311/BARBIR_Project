# V2 kafe — 4-bosqich: bonus / keshbek (2026-12-26)

Modul switchi: `loyalty` ("Bonus (keshbek)"). Ishlaydi faqat fast-food / kafe + `loyalty` yoqilganda. Bozor: R-Keeper,
Paloma365, Poster O'zbekistonda loyallikni alohida sotadi; R-Keeper mijozni telefon / Telegram orqali taniydi. Biz eng
oddiy, oflayn ishlaydigan variantni qildik: mijoz = telefon raqami, bonus = so'm.

## Sozlamalar (`CafeFeatures`, `cafe_features` hodisasi bilan hamma kassaga)
| maydon | standart | chegara | ma'nosi |
|---|---|---|---|
| `loyalty` | false | | modul |
| `loyalty_pct` | 5 | 0..20 | to'langan pulning necha foizi bonus bo'ladi |
| `loyalty_min_sale` | 0 | 0..10 000 000 | shundan kam to'lovga bonus yozilmaydi |
| `loyalty_max_share_pct` | 50 | 0..100 | chekning (qo'lda chegirmadan keyin) eng ko'pi necha foizi bonus bilan |

Standart qiymatdagi maydonlar JSON'ga yozilmaydi (`skip_serializing_if`), modulga tegmagan egalarning profili bayt-bayt
o'zgarmaydi. "Har N-chi qahva bepul" — doiradan tashqari.

## Ledger (append-only)
```sql
cafe_loyalty_entries (id TEXT PK /*UUID v7*/, phone TEXT /*+998 90 123 45 67*/, delta INTEGER, sale_id TEXT,
                      kind TEXT /*earn|spend|refund_reversal*/, created_at TEXT, UNIQUE(sale_id, kind, phone))
```
Balans = telefon yozuvlari yig'indisi. Hech narsa joyida o'zgartirilmaydi — boshqa kassalardan kelgan yozuvlar qo'shiladi
xolos, balanslar yaqinlashadi. Kod: `desktop/src/cafe/loyalty.rs` (+ `loyalty_tests.rs`), schema `cafe/schema.rs` orqali.

## Checkout
1. Kassir "+ Bonus (mijoz telefoni)" ni bosadi, 9 ta raqamni teradi → balans va "bu chekda X so'mgacha" ko'rinadi.
   "Bonus bilan to'lash" yoki "Faqat bonus yig'ish". Mijoz chek slotiga biriktiriladi (kutayotgan cheklar bilan suriladi).
2. UI: `bonus = min(balans, floor((jami − qo'lda chegirma) × ulush / 100))`, jami shuncha kamayadi, xizmat haqi qolgan
   summadan hisoblanadi (bonus chegirma bo'lgani uchun).
3. `CheckoutInput.cafe.loyalty = {phone, spend_uzs}` (faqat modul yoqilganda; aks holda maydon yo'q). Tranzaksiyada
   (`db/sales/checkout.rs`): qo'lda chegirma tekshiruvlari (xodim chegarasi bonusga tegmaydi) → `loyalty::plan_tx` jonli
   balans va chegarani qayta tekshiradi (oshsa sotuv rad etiladi) → `discount_uzs = qo'lda + bonus`.
4. Sotuv yozilgach, SHU tranzaksiyada: `spend` (−bonus) va `earn` yozuvlari + har biriga `loyalty_entry` outbox qatori.
   `earn = floor((total_uzs − debt_uzs) × pct / 100)`, `total − debt < min_sale` bo'lsa 0. Ya'ni bonus faqat haqiqatda
   olingan pulga (naqd + karta, bonus va nasiyasiz) yoziladi.

### Nega bonus = chegirma (to'lov turi emas)
Bonus — do'kon bergan imtiyoz, pul emas. Uni `discount_uzs` ga qo'shsak: chek jami, smena naqd/karta summalari, foyda va
fiskal chek faqat haqiqiy pulni ko'radi; fiskal provayderlar chegirmani allaqachon to'g'ri taqsimlaydi; serverdagi
hisobotlar, Telegram va analitika o'zgarishsiz to'g'ri ishlaydi. Yangi to'lov kanali (`bonus_uzs`) esa sales jadvali,
smena, Z-hisobot, sync payload, backend modeli va fiskal integratsiyaning hammasini o'zgartirishni talab qilardi va OFD
uchun "pulsiz to'lov" sifatida noaniq bo'lardi. Narxi: hisobotlarda bonus oddiy chegirma bilan birga ko'rinadi (ledger
alohida turadi).

## Vozvrat
`refund_sale_*` tranzaksiyasida `loyalty::refund_tx`: shu sotuvning `earn + spend` yig'indisi teskari ishorali bitta
`refund_reversal` yozuvi (telefon bo'yicha) — sarflangan bonus qaytadi, yozilgan bonus olinadi. Sotuv faqat bir marta
qaytariladi; takroriy chaqiruv hech narsa yozmaydi. Bonussiz sotuv (do'kon) — no-op.

## Chek
Kafe sotuvida (`CafeOrderRecord.loyalty`, `#[serde(skip)]` — hech qachon sync'ga ketmaydi; qayta chop etishda ledger'dan
tiklanadi): "Chegirma:" faqat qo'lda qismi, keyin "Bonus: -X so'm"; JAMI va "Qaytim" dan keyin "Bonus + Z so'm" va
"Bonus qoldig'i: Y so'm" (shu chekdan keyingi balans). Ekrandagi "TO'LANDI" kartasida ham "Bonus -X · Bonus +Z · qoldiq Y".
Do'kon cheki o'zgarmagan.

## Sinxronizatsiya
Yangi hodisa `loyalty_entry` (payload = ledger qatori). Backend: migratsiya `022_loyalty.sql` (`loyalty_entries`,
PK `(shop_id,id)`, unique `(shop_id,sale_id,kind,phone)`), JSON store `loyalty` map; `ON CONFLICT DO NOTHING`, takrorlar
relay qilinmaydi. Boshqa kassalar pull'da `INSERT OR IGNORE` qiladi (o'z switchidan qat'i nazar). `docs/SYNC_PROTOCOL.md`
"Cafe loyalty". Tenant backup'ga kiritildi.
Tiklash: `GET /api/v1/restore/snapshot?section=loyalty` (butun do'kon ledger'i, `loyalty_entry` shaklida). Kassa o'z
hodisalarini tiklash (own-event recovery) tugaganda shu bo'limni bir marta `INSERT OR IGNORE` bilan oladi
(`Database::import_loyalty_snapshot`); eski server 400 `{"error":"invalid_section"}` (yoki 404 / JSON store 501)
qaytaradi — o'tkazib yuboriladi. Boshqa har qanday 400 (`invalid_cursor` va h.k.) — log (WARN), tiklash qurollangan
qoladi va keyingi tikda qayta uriniladi. 400 sahifa (`MAX_SNAPSHOT_PAGES`, 200 000 yozuv) chegarasiga yetilsa tiklash
tugaydi, lekin WARN yoziladi (bonus tarixi to'liq bo'lmasligi mumkin).

API: `GET /api/v1/loyalty/{phone}` → `{phone, balance, entries}` (20 ta oxirgisi). Telegram: `/bonus 90 123 45 67`.

## Egasi uchun yo'l
Ombor > Sozlamalar > Kassa va printer > "Biznes turi va modullar": Fast-food yoki Kafe → "Bonus (keshbek)" ni yoqing →
o'ng ustunda "BONUS (KESHBEK)": keshbek %, "Bonus bilan to'lov" ulushi, "Bonus uchun eng kam xarid" → Saqlash.
Kassada (menyu tugmalari ekrani) jami ustida "+ Bonus (mijoz telefoni)"; oddiy kassa ekranida to'lov panelidagi "+ Bonus".

## Cheklovlar / xavflar
- Oflayn ikki kassa bir vaqtda bir xil balansni sarflasa (sync kelmasdan), balans manfiy bo'lishi mumkin; keyingi
  xaridlarda manfiy balansdan sarflab bo'lmaydi, yig'ilgan bonus uni qoplaydi. Shuningdek, bonus sarflangan sotuvdan oldingi
  sotuv qaytarilsa ham manfiy bo'lishi mumkin.
- Tugma ikkala kassa ekranida: menyu plitkalari ekranida jami ustida, oddiy (shtrix-kod) kassa ekranida "Ro'yxat ·
  Chek kerak emas · + Bonus" qatorida (joy tor: u yerda faqat holat "Bonus ✓", summa jamining ichida).
- Ekrandagi chek ko'rinishi (preview) bonusni alohida qator qilib ko'rsatmaydi (chegirma ichida); bosma chek ko'rsatadi.
- "Tovarlar ro'yxati" (pre-chek) bonusni "Chegirma" ichida ko'rsatadi.
- Telefon raqami = shaxsiy ma'lumot: faqat ledger'da, chekda faqat bonus summalari.
- Telefon orqali SMS tasdiq yo'q: kassir istalgan raqamni kiritib bonus sarflay oladi (egasining ulush chegarasi bilan).

## Oflayn ikki marta sarflashga qarshi oddiy himoya (SMS'siz)
1. **Bir chekda eng ko'pi** — egasi sozlaydigan `loyalty_max_share_pct` (standart 50%, 0..100): chekning (qo'lda
   chegirmadan keyin) shu foizidan ko'pi bonus bilan to'lanmaydi. Bitta noto'g'ri / ikki marta sarflangan bonusdan
   zarar shu bilan cheklanadi.
2. **Tasdiqlanmagan bonus sarflanmaydi** (faqat bir nechta kassali do'kon): sarflash mumkin =
   `min(mahalliy balans, server tasdiqlagan balans − shu kassaning hali yuborilmagan sarflari)`, manfiy emas.
   "Server tasdiqlagan balans" = ledger, shu kassaning outbox'da hali `pending` turgan yozuvlarisiz (pull'dan,
   restore snapshot'dan kelgan va server qabul qilgan o'z yozuvlari). `failed` qatorlar hisobga olinmaydi (server ularni
   butunlay rad etgan — ularni hech narsa tasdiqlamaydi, aks holda bunday bonus abadiy sarflanmay qolardi).
   Amalda: oflayn shu kassada yig'ilgan bonus server qabul qilguncha kutadi. Kod: `loyalty::offline_spendable`,
   `pending_conn`, `spendable_conn`; UI (`bonus_for`, telefon oynasi) va tranzaksiya (`plan_tx`) bir xil sonni
   ishlatadi. Onlayn outbox 10 soniyada bo'shaydi — farq sezilmaydi; oflayn oynada "X so'm bonus server tasdiqlagach
   ishlatiladi" deb yoziladi.
   **"Bir nechta kassa" belgisi:** pull'da BOSHQA device_id'dan `sale` / `loyalty_entry` / `shift_open` /
   `shift_close` / `cash_op` hodisasi kelgan bo'lsa (`settings.cafe_peer_kassa_seen`, birinchi ko'rilgan device_id,
   `loyalty::note_remote_device`). `shop_sync_token` belgi EMAS — har bir litsenziyali kassada bor. Telefon ilovasi
   (faqat ombor/katalog hodisalari) va web panel belgini qo'ymaydi. Belgi qo'yilgach o'chmaydi (ikkinchi kassa olib
   tashlansa ham — faqat oflayn paytda farq qiladi). Bitta kassa oddiy balansni ishlatadi — mijoz yig'ganini doim
   (oflayn ham) sarflay oladi. Ikkinchi kassa birinchi pull'gacha (bir-birini hali ko'rmagan) "bitta" hisoblanadi.
   Halol baho: bu band ikki marta sarflashni TO'XTATMAYDI — u faqat boshqa kassalar hali ko'rmagan bonusni sarflashni
   kechiktiradi; asosiy himoya 1-band (ulush chegarasi).
3. Qolgan xavf: ikki kassa bir vaqtda oflayn bo'lib, bir xil TASDIQLANGAN balansni sarflasa — buni mahalliy ma'lumot
   bilan to'xtatib bo'lmaydi; 1-band zararni cheklaydi, balans manfiy bo'lib keyingi xaridlarda qoplanadi.
