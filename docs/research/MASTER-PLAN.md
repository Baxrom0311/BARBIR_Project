# Bari Biz! — to'liq SaaS tizimi: umumiy reja (2026-12-28)

Bu hujjat 8 ta tadqiqotning xulosasi. Tafsilot va manbalar har bir hujjatda:
`saas-architecture.md`, `web-backoffice.md`, `vendor-admin-billing.md`, `system-requirements.md`,
`business-analysis.md`, `pos-uzbekistan.md`, `pos-global.md`, `pos-opensource.md`.
Raqamlarning ko'pi taxmin yoki ikkilamchi manba; asl hujjatlarda belgilangan.

## 1. Asosiy qaror: oflayn-birinchi + bulut markaz
- Kassa internetsiz sotishda davom etadi (bizning asosiy ustunligimiz). Server egasi va biz uchun asosiy manba.
- To'liq onlayn kassa qilinmaydi: monoblokdagi internet uzilishlari buni amalda ko'rsatdi.

## 2. Tizim tarkibi (maqsad)
| Qism | Kim uchun | Vazifasi |
|---|---|---|
| Kassa (desktop) | Kassir | Sotuv, vozvrat, smena, uskunalar, oflayn |
| Telefon ilova | Egasi, omborchi | Bugun, ombor, inventarizatsiya, buyurtma |
| Veb panel (egasi) | Egasi | Kassadagi deyarli hamma boshqaruv + hisobot + obuna to'lovi |
| Admin panel (biz) | Bari Biz! jamoasi | Har bir mijoz, qurilma, litsenziya, to'lov, yangilanish, ogohlantirish |
| Server (Go + Postgres) | Hammasi | Tenantlar, sinxron jurnali, API, billing, monitoring |

Faqat kassada qoladi: sotuv, vozvrat, smena ochish/yopish, kassa pul, uskuna sozlamalari, egasi PIN'i.

## 3. Tenant (har mijoz alohida) modeli
- Bitta baza + `shop_id` + **Postgres RLS** (Row-Level Security). Minglab kichik do'kon uchun AWS/Azure/Crunchy tavsiyasi; har do'konga alohida baza 50 dan oshganda og'irlashadi.
- `tenants.cell` ustuni hozirdan: katta mijozni keyin alohida bazaga ko'chirish uchun.
- Hozirgi xavflar: izolyatsiya faqat qo'lda yozilgan `WHERE shop_id`; do'kon aniqlanmasa `default` ga tushadi; litsenziyalar `licenses.json` faylida; global tokenlar qaytarib olinmaydi.

## 4. Hech bir mijoz va ma'lumot yo'qolmasligi
- **Ma'lumot:** uzluksiz zaxira (PITR) ikkinchi joyga; maqsad: ko'pi bilan 15 daqiqa yo'qotish, 4 soatda tiklash (hozir 24 soatgacha). Oylik tiklash mashqi.
- **Mijoz:** admin panelda 23 ta ogohlantirish qoidasi, masalan: kassa 24 soat jim, do'kon 72 soat jim, zaxira 48 soatdan eski, sotuv keskin tushdi, litsenziya/sinov tugayapti, mijozga bog'lanmagan do'kon (har kuni 0 bo'lishi kerak). Har kuni Telegram xulosa bizga.
- **Qurilma:** heartbeat'ga versiya, printer, disk, soat, yuborilmagan hodisalar, oxirgi xato qo'shiladi; yangilanish bosqichma-bosqich (avval o'z do'konimiz), imzo yoqiladi.

## 5. Biznes model (taxmin, sizning qaroringiz)
| Tarif | Narx | |
|---|---|---|
| Bepul | 0 | 1 kassa, oflayn POS |
| Do'kon | 149 000 so'm/oy | bulut, telefon, hisobotlar |
| Biznes | 249 000 so'm/oy | + kengaytirilgan |
| Tarmoq | 199 000 so'm/do'kon | 2–10 do'kon |
- Yillik: 2 oy bepul; 14 kun sinov; uskuna to'plami ~5,2 mln (3 oy "Do'kon" bilan); diler 30% → 15%.
- Zararsizlik ~375 pullik do'kon; 12 oy maqsad: 900 foydalanuvchi, 400 pullik, MRR 80 mln so'm.
- To'lov: avval hisob-faktura + Payme/Click havolasi (avtomatik yechishsiz), keyin rozilik bilan saqlangan karta, keyin Didox e-faktura.
- To'lov kechiksa: kassa sotishda davom etadi, faqat bulut imkoniyatlari to'xtaydi (tavsiya).

## 6. Bosqichlar
| Bosqich | Muddat (taxmin) | Ish |
|---|---|---|
| 0. Poydevor | 1–2 hafta | `default` ga tushishni xatoga aylantirish, uzluksiz zaxira + tiklash mashqi, metrikalar, "A do'kon B ni ko'rmaydi" testi har endpoint uchun, staging muhiti |
| 1. Tenant va admin | 3–5 hafta | Tenant/tarif/litsenziya Postgres'da, shaxsiy admin akkauntlari + 2FA + audit, admin panel (mijozlar, qurilmalar, ogohlantirishlar), Telegram hamma do'kon uchun |
| 2. Egasi veb paneli | 4–8 hafta | `/api/v1/web/shops/{id}/...` qatlami, avval faqat ko'rish (savdo, cheklar, ombor, smena, hisobot), keyin xavfsiz tahrir (tovar, narx, kirim, ta'minotchi, nasiya, xodim) sinxron hodisalari orqali |
| 3. Obuna va to'lov | 3–4 hafta | Tariflar, hisob-faktura, Payme/Click, litsenziya holati → kassa, oferta |
| 4. RLS va masshtab | 3–4 hafta | RLS jadvalma-jadval, eksport/o'chirish, `sync_log` saqlash muddati, keyin pooler/replika/O'zbekistonda hosting |
| 5. Integratsiyalar | provayderga bog'liq | Fiskal virtual kassa (reyestrdan), MXIK, UzQR, Asl Belgisi tekshiruvi |

## 7. Sizdan kerak qarorlar
1. Tariflar va narxlar (5-bo'lim) va to'lov kechikkanda kassa siyosati.
2. Serverni qayerda saqlash: hozirgi xorijiy server yoki O'zbekiston (UzCloud / Servercore). 2026-03 qonun o'zgarishi xorijni hozircha ruxsat etadi, lekin yurist tasdiqlashi kerak.
3. To'lov provayderi: Payme, Click yoki ATMOS (saqlangan karta uchun eng aniq hujjat ATMOS'da).
4. Fiskal provayder va do'konlarning majburiyati (YaTT/MChJ) — buxgalter/soliq bilan.
5. Maqsadlar: ishlash vaqti 99,5%, yo'qotish ≤15 daqiqa, tiklash ≤4 soat, oflayn 30 kun, litsenziya imtiyozi 14 kun.
6. Yangilanish imzo kaliti va admin 2FA usuli.

## 8. Tekshirilishi shart
- Jonli `DATABASE_URL` qaysi rol bilan ishlaydi (superuser bo'lsa RLS ishlamaydi).
- Zaxira cron'i haqiqatan ishlaydimi va serverdan tashqari nusxa bormi (bugungi zaxira skripti "offsite remote not configured" dedi).
- 943-son qaror (savdo dasturi reyestri) bo'yicha Soliq qo'mitasining yozma javobi.
- Haqiqiy hodisa hajmi `sync_log` dan o'lchanishi (masshtab raqamlari taxmin).
- ~~Server tiklangandan keyin kassalar 30 kunlik hodisalarni qayta yuborishi uchun mexanizm yo'q.~~ Qilindi: `server_epoch` (migratsiya 030), `/health` va push javobida `data_epoch`; tiklashdan keyin epoch aylantiriladi (`docs/ops/README.md`). Mobil ham: bulut qabul qilgan amallarini 30 kun (≤3000 ta) saqlaydi va epoch o'zgarsa qayta yuboradi (`mobile/lib/core/services/epoch_logic.dart`).
- Kassadagi qaysi ma'lumotlar bulutga bormaydi: `docs/research/sync-coverage.md`.
