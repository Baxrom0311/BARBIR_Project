# V2 kafe — egasi uchun "nazorat" ogohlantirishlari (2026-12-28)

Telegram bot kafe / fast-food do'konida shubhali yoki xizmat sifatiga oid hodisalarni egasiga deyarli real vaqtda
yuboradi: oshxonaga yuborilgandan keyingi vozvrat, bitta kassirning ko'p vozvrati, oshxonaning juda kechikishi,
javobsiz QR chaqiruv, kuryerda uzoq qolgan naqd pul, katta chegirma/bonus. G'oya: URY (ERPNext restoran qo'shimchasi)
dagi "bekor qilish / kechikish" alertlari (`docs/research/2026-12-28-open-source-pos.md`, 3-band).

Faqat server tomoni (Go). Kassa, telefon va sinxron protokol o'zgarmagan: hamma kerakli ma'lumot allaqachon serverga
keladi (`sale` + `refund_of_sale_id`, `cafe` obyekti, `cafe_kitchen_status`, `cafe_prep_time`, `qr_calls`,
`cafe_delivery_status`, `loyalty_entry`).

## Egasi uchun (UI yo'li)
1. Kassada biznes turi Fast-food yoki Kafe bo'lsin (Ombor → Sozlamalar → Biznes turi va modullar). Oddiy do'konda
   `/nazorat` faqat izoh qaytaradi, checker hech narsa yubormaydi.
2. Telegram botda **`/nazorat`** — holat (YOQILGAN / O'CHIQ), 6 qoida va ularning chegaralari, buyruqlar ro'yxati.
3. **`/nazorat on`** — yoqish (standart: o'chiq). Faqat yoqilgandan keyingi hodisalar xabar qilinadi (eski vozvratlar
   to'lqini kelmaydi). Istisno: yoqilgan paytda allaqachon yo'lda bo'lgan kuryerlar (naqd hozir ularda).
   **`/nazorat off`** — o'chirish (chegaralar saqlanib qoladi).
4. Chegaralar (0 = shu qoida o'chiq):

| Buyruq | Standart | Ma'nosi |
|---|---|---|
| `/nazorat vozvrat 80000` | 50 000 | Shu summadan katta har qanday vozvrat. Oshxonaga yuborilgan buyurtma vozvrati summadan qat'i nazar doim xabar qilinadi |
| `/nazorat smena 3 20` | 3 va 20% | Bitta kassir bitta smenada ≥ 3 ta vozvrat **yoki** sotuvlarining ≥ 20% i (foiz qoidasi kamida 10 ta sotuv va 2 ta vozvratdan) |
| `/nazorat oshxona 2` | 2 | Oshxona ekrani chiptasi tayyorlash vaqti > 2 × kechikish chegarasi (planshetdagi "qizil" chegarasi) |
| `/nazorat chaqiruv 5` | 5 daqiqa | QR "Ofitsiantni chaqirish" / "Hisobni so'rash" shuncha vaqt tasdiqlanmasa (1–15) |
| `/nazorat kuryer 2` | 2 soat | Naqd to'lovli (COD) yetkazma kuryerga berilgandan ("Yo'lda") keyin shuncha vaqt "Yetkazildi" bo'lmasa (1–24 soat) |
| `/nazorat chegirma 50000` | 50 000 | Bitta chekda chegirma (qo'lda + bonus) shu summadan katta |

   `/nazorat standart` — standart qiymatlar (yoqilgan/o'chiq holati o'zgarmaydi). Summa `80000`, `80 000`, `80_000`
   ko'rinishida yozilishi mumkin.

## Xabar ko'rinishi
Har daqiqada bitta umumiy xabar (yangi narsa bo'lsa), HTML, barcha nomlar escape qilingan va 40 belgigacha qisqartirilgan:

```
NAZORAT

⚠️ Vozvrat: #12 (Stol 4), 85 000 so'm, kassir Aziz, oshxonaga yuborilgan edi — buyurtma to'liq bekor qilindi
⚠️ Vozvrat: chek #7, 60 000 so'm, kassir Ali

🔁 Ko'p vozvrat: kassir Aziz — smenada 3 ta vozvrat (100 000 so'm), 9 ta sotuvga

💸 Katta chegirma: chek #17, 60 000 so'm (qo'lda 40 000 + bonus 20 000), 30%, kassir Aziz

🛵 Kuryerda naqd: #30, 120 000 so'm, kuryer Ali, 2 soat 30 daqiqa dan beri qaytmadi

🔔 Javobsiz chaqiruv: Stol 5 — ofitsiant chaqirdi, 7 daqiqa oldin

🍳 Oshxona juda kechikdi: 2 ta chipta
• #21 Gril — 33 daq 20 s (chegara 15 daq 00 s)
• #22 — 31 daq 40 s (chegara 15 daq 00 s)

/nazorat — sozlamalar
```

Bo'limda ko'pi bilan 5 qator, keyin "… yana N ta".

## Qoidalar (aniq)
- **Vozvrat (1):** `sales.is_refund` qatori (`created_ts` bo'yicha). Buyurtma raqami `refund_of_sale_id` → `cafe_orders`
  orqali; bog'lanmagan vozvratda `chek #receipt_number`. "Oshxonaga yuborilgan" = `kitchen_status = 'printed'` yoki shu
  savdo uchun oshxona ekrani chiptasi (`cafe_prep_times.sale_id`) bor. "To'liq bekor qilindi" = bog'langan vozvratlar
  yig'indisi ≥ buyurtma summasi. Kalit `refund:<sale id>`.
- **Ko'p vozvrat (2):** shu oynada vozvrati bo'lgan smenalar, `(shift_id, cashier_name)` bo'yicha vozvrat va sotuv soni.
  Smena + kassir uchun bir marta (`shift:<shift>:<kassir>`).
- **Oshxona (3):** `cafe_prep_times`, `late_after_sec > 0 AND prep_sec > koeffitsient × late_after_sec`, `ready_at`
  bo'yicha. Spam bo'lmasligi uchun 15 daqiqalik oynada bitta xulosa (`late-batch:<oyna>` kaliti); oyna band bo'lsa yangi
  chiptalar keyingi oynani kutadi (boshqa qoidalar kutmaydi). Chipta kaliti `late:<ticket id>`.
- **Chaqiruv (4):** `qr_calls.acked_at IS NULL` va `created_at ≤ hozir − N daqiqa` (oxirgi 1 soat). `call:<id>`.
- **Kuryer (5):** `cafe_orders.delivery->>'payment' = 'cod'`, oxirgi status `on_way`, `delivery_status_at` (yo'q bo'lsa
  buyurtma vaqti) ≤ hozir − N; oxirgi 24 soat; to'liq qaytarilgan buyurtma tashqarida. `cod:<order id>`.
  Status hodisasi yo'q (pishmoqda / eski kassa) buyurtmalar hisobga olinmaydi — eski kassalar soxta alert bermasin.
- **Chegirma (6):** `sales.discount_uzs ≥ N` (kassa bonusni ham `discount_uzs` ga qo'shadi); bonus qismi
  `loyalty_entries kind='spend'` dan. `discount:<sale id>`.

## Dedupe va cheklovlar
- Har hodisa kaliti `cafe_alerts_sent (shop_id, key)` ga xabar yuborilishidan **oldin** `INSERT ... ON CONFLICT DO
  NOTHING RETURNING` bilan yoziladi: server qayta ishga tushsa ham bir marta. Yuborish muvaffaqiyatsiz bo'lsa o'sha
  hodisa yo'qoladi (takror spamdan yaxshiroq). Kalitlar 7 kundan keyin o'chiriladi (soatiga bir marta).
- Bir tekshiruvda bitta xabar (daqiqasiga ≤ 1), soatiga ≤ 12 xabar (xotirada, sliding window); chegara oshsa hodisalar
  claim qilinmaydi va keyingi soatda chiqadi (oyna ichida bo'lsa).
- Oynalar: vozvrat / chegirma / oshxona — `max(yoqilgan vaqt, hozir − 12 soat)`. Kassa 12 soatdan ko'p oflayn bo'lsa, o'sha
  hodisalar alert bermaydi (hisobotlarda baribir bor).

## Server
- Migratsiya `028_cafe_alerts.sql`: `cafe_alert_settings (shop_id, enabled, enabled_at, config JSONB, updated_at)`,
  `cafe_alerts_sent (shop_id, key, sent_at)`.
- `models/cafe_alerts.go`: `CafeAlertSettings` (standartlar, clamp, JSON — yo'q kalit standartni oladi), so'rov va fakt
  turlari. `db/cafe_alerts.go`: `CafeAlertStore` (faqat PostgreSQL `*Store`; JSON-fayl store'da `/nazorat` "faqat
  PostgreSQL" deydi). `telegram/cafe_alerts.go`: qoidalar (sof funksiyalar), dedupe, limiter, `RunCafeAlerts`
  (har daqiqa). `telegram/nazorat_cmd.go`: buyruq. `cmd/server/main.go` checker'ni doim ishga tushiradi (bot bo'lsa);
  yoqilmagan do'kon uchun bir tekshiruv = bitta settings so'rovi.
- Bot faqat `default` do'kon egasiga xizmat qiladi (boshqa Telegram alertlar kabi); sozlama va kalitlar baribir
  `shop_id` bo'yicha saqlanadi.

## Testlar
- `telegram/cafe_alerts_test.go`: har qoida (matn, escape, chegaralar, 0 = o'chiq), so'rov oynalari, dedupe (takror
  tekshiruv bo'sh, yangi hodisa yolg'iz), oshxona xulosasi cooldown'i, qator chegarasi, soatlik limit, oddiy do'kon jim,
  `/nazorat` buyruqlari va xatolari, JSON store.
- `db/cafe_alerts_pg_test.go` (PostgreSQL): sozlama (enabled_at saqlanishi, do'konlar ajratilgan, qisman JSON),
  claim/sent/prune, har qoidaning SQL faktlari (oshxonaga yuborilgan / ekran chiptasi / bekor qilingan, smena sanog'i,
  kech chiptalar, javobsiz chaqiruvlar, COD, bonusli chegirma, boshqa do'kon).

## Cheklovlar / keyinroq
- Oshxona kechikishi faqat "TAYYOR" bo'lgan chiptalar bo'yicha (server ochiq chiptalarni ko'rmaydi): hali tayyor bo'lmagan
  juda kech chipta tayyor bo'lgandagina xabar qilinadi.
- Ofitsiant nomi (stol raundi) emas, chekdagi kassir nomi ko'rsatiladi.
- Stol uzoq band turishi (URY "long table occupancy") yo'q: ochiq stollar serverga sinxron qilinmaydi.
