# Ertalabgi hisobot (2026-12-26)

Holat: `main` da hamma tuzatish birlashgan, CI to'liq yashil (kassa 401 test, server + Postgres, telefon, versiya).
**Hech narsa jonli tizimga o'rnatilmagan** (server, monoblok, telefon eski holatda).

## Qilingan ishlar
- 1-to'lqin: pul va xavfsizlik (vozvrat bo'linishi, PIN qulfi, DataMatrix kassalararo, xodim sinxroni, chegirma chegarasi, smena jami), sinxronizatsiya, server, UI/printer, telefon (do'kon identifikatori, navbat, PIN qulfi).
- 2-to'lqin: server katalogi (200 limit, sahifalash, SKU yagonaligi, `/health`), kassir va ombor qulayligi, telefon "Bugun" ekrani va uzluksiz kamera, kassa barqarorligi (zaxira, buzilgan bazani tiklash, yagona nusxa, log), yangilanish imzosi va orqaga qaytish, versiya 1.1.0, hujjatlar.
- Repo yangi akkauntga (public) ko'chirildi, eski tarix `/Users/baxrom/ish_full/BARBIR_old_git_backup/` da.

## Sizning qarorlaringiz
1. **DeepSeek kalitlarini almashtiring** (ikkalasi chatda ochilib qolgan); yangisini serverda `/etc/baribiz.env` ga qo'ying.
2. **Yangilanish imzosi:** kalit juftligi yaratish, `UPDATE_SIGNING_KEY` GitHub maxfiy kaliti, ochiq kalitni `UPDATE_PUBKEY` ga yozish (qadamlar `docs/RELEASING.md`).
3. **APK release imzosi** (keystore + CI maxfiy kalitlari); birinchi release APK dan oldin telefondan eski debug-imzoli ilovani o'chirish kerak.
4. **Egasi PIN'ini unutsa:** aktivatsiya kodi endi ekranda bir marta ko'rsatiladi/chop etiladi. Tavsiya: qog'ozga chop etish + serverdan bir martalik tiklash tokeni.
5. **Qoldiq 0 bo'lsa sotuv:** (a) sozlama, (b) egasi PIN'i bilan har sotuvda. Tavsiya: (b).
6. **Foyda ta'rifi:** o'rtacha tannarx / tannarxi 0 qatorlarni belgilash / hisobdan chiqarishni ayirish va "Yalpi foyda" deb atash.
7. **Kassa pul (chiqim/kirim) tasdig'i:** 50 mln so'mdan yuqorisi uchun egasi PIN'i, hozir kassirga qat'iy rad. PIN oynasini ulash kerakmi?
8. **Xodim hodisalarini egasi kaliti bilan imzolash** (token egasi kassir PIN'ini o'zgartirishi mumkin).
9. **`licenses.json` → Postgres:** tavsiya ikki bosqichli o'tish; hozircha `LICENSE_STORE_PATH` majburiy va zaxiraga qo'shiladi.
10. **Chekni to'lov usuli bo'yicha tuzatish** (sotuvdan keyin Naqd/Karta almashtirish): tavsiya "Chekni tuzatish" hodisasi (yangi hodisa turi).
11. **Bitta kishilik do'kon:** "Men uchun kassir yarat" qisqa yo'li qilindi; egasi to'g'ridan sotishi qoidani o'zgartiradi, qaror sizniki.
12. **Serverga yangi endpointlar:** `GET /sync/pull?include_self=1` (kassa o'z hodisalarini tiklashi uchun, usiz tiklash ishlamaydi), `POST /heartbeat` (+ jim kassa ogohlantirishi), `kassa_no` ajratish, `GET /reports/today`.
13. **Go 1.22 qo'llab-quvvatlanmaydi:** versiyani yangilash; zaxira skriptini repoga qo'shish.

## Tavsiya etilgan o'rnatish tartibi (tasdig'ingizdan keyin)
1. Serverni yangilash (zaxira + migratsiya 015/016), `/health` ni tekshirish.
2. Monoblok: fast yoki CI optimallashtirilgan `.exe`, zaxira bilan (`upg2.ps1`), demo ma'lumotni tozalash.
3. Telefon: `nice` bilan bitta APK.

## Hali tekshirilmagan (monoblokda ko'z bilan ko'rish kerak)
- Kassa: 5 ta tezkor naqd tugmasi 276 px ustunga sig'ishi; Aralash oyna balandligi; ekran klaviaturasi fokusda ochilishi (Ombor, Sozlamalar); Kirim chap kartasi klaviatura bilan.
- Telefon: 6 ta pastki tab 360dp ekranda.
- Kassa yangi sinxronizatsiya qoidalari va telefon "Bugun" ekrani haqiqiy server bilan.
