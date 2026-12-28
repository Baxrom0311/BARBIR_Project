# V2 kafe — oshxona tayyorlash vaqti (2026-12-28)

Oshxona ekrani (KDS) chiptasi "TAYYOR" bo'lganda tayyorlash vaqti yoziladi: kassada bugungi o'rtacha vaqt, Telegram
`/kafe` hisobotida o'rtacha, 90-persentil, kechikkanlar soni va eng sekin bo'lim. Oshxona ekranida kartochka
sozlanadigan chegaradan keyin qizil bo'ladi.

## Egasi uchun (UI yo'li)
1. Kassa > "Biznes turi va modullar" (Fast-food / Kafe) > **Oshxona ekrani** yoqilgan bo'lsin.
2. Shu oynadagi "EKRAN MANZILLARI" > "Oshxona ekrani (planshet)" kartasida **"KECHIKISH: KARTOCHKA QIZIL BO'LADI"**:
   `−` / `+` (3..120 daqiqa, 30 gacha 1 daqiqadan, keyin 5 daqiqadan; standart 15). Darhol saqlanadi (SAQLASH shart emas),
   faqat shu kassada. Planshetdagi kartochka chegaraning 2/3 qismida sariq, chegarada qizil bo'ladi (keyingi so'rovda,
   2 soniya ichida).
3. Ombor > Analitika > **Kafe** tabi: **"TAYYORLASH (BUGUN)"** — bugungi o'rtacha vaqt (`8:05`), ostida `12 ta · 90%: 12:30`
   yoki kechikkan bo'lsa `12 ta · 2 ta kechikdi` (qiymat sariq). Davr tugmasidan qat'i nazar doim bugun. Oshxona ekrani yoki
   tablo moduli yoqilgandagina ko'rinadi.
4. Telegram `/kafe [bugun|kecha|hafta]`: **"Oshxona vaqti (N ta chipta)"** — `O'rtacha: 8 daq 05 s • 90%: 19 daq 00 s`,
   `Kechikkan (ekranda qizil): 4 ta`, `Eng sekin bo'lim: Gril (o'rtacha 12 daq 30 s)`. Ma'lumot bo'lmasa blok yo'q.

## Vaqt belgilari (kassa, `cafe_prep_tickets`)
- `created_at` = oshxonaga yuborilgan vaqt (chipta darhol `cooking`; alohida "boshladi" tugmasi yo'q, shuning uchun
  "started_at" = "sent_at").
- `ready_at` = "TAYYOR" (planshet) yoki kassadagi "Tayyor"; "Qaytarish" uni o'chiradi, keyingi "TAYYOR" yangidan yozadi.
- `served_at` = "Berildi".
- Yangi ustun `station` (`cafe/schema` uslubida `ALTER TABLE ... ADD COLUMN` agar yo'q bo'lsa): "Oshxona bo'limlari" moduli
  yoqiq bo'lsa chiptadagi barcha taomlar boradigan yagona bo'lim nomi (bo'limga bog'lanmagan kategoriya = "Oshxona"),
  aralash chipta yoki modul o'chiq = "". Chipta yaratilganda bir marta hisoblanadi.
- Kechikish chegarasi: lokal sozlama `cafe_kds_late_min` (sinxron qilinmaydi; KDS shu kassadan beriladi).
  `GET /cafe/kds/data` javobida `late_sec`.

## Sinxron hodisa `cafe_prep_time`
To'liq protokol: `docs/SYNC_PROTOCOL.md` "Cafe kitchen preparation times".
- Faqat kafe / fast-food + **`kds` moduli yoqiq** bo'lsa (faqat tablo yoqiq bo'lsa hodisa yo'q; lokal hisob baribir ishlaydi).
- Chipta `ready` bo'lgan o'sha SQLite tranzaksiyada outbox'ga yoziladi (har o'zgargan chiptaga bitta).
- Payload: `ticket_id, order_ref, sale_id, order_no, order_type, station, items, sent_at, ready_at, prep_sec,
  late_after_sec`. `late_after_sec` hodisa bilan keladi, shuning uchun Telegram'dagi "kechikkan" planshetdagi qizil
  kartochkalar bilan aynan bir xil sanaladi.
- **Nega yangi tur, `cafe_kitchen_status` kengaytmasi emas:** u hodisa chek printeri natijasi (`kitchen_status`
  majburiy, oxirgi yozuvchi yutadi buyurtma bo'yicha) — tayyorlash vaqti chipta bo'yicha va buyurtma hali to'lanmagan
  (stol raundi) bo'lishi mumkin. Har bir server (dastlabki importdan beri) noma'lum turni qabul qiladi
  (`sync_log`ga yozadi, proyeksiyasiz), kassalar pull'da e'tiborsiz qoldiradi — eski serverda hech narsa rad etilmaydi
  yoki "park" qilinmaydi.

## Server
- Migratsiya `026_cafe_prep_times.sql`: `cafe_prep_times` (PK `(shop_id, id)`), indeks `(shop_id, ready_at)`.
- Upsert: bir chipta uchun eng yangi `ready_at` yutadi. `sync_log`ga yozilmaydi (boshqa qurilmalarga kerak emas).
- JSON do'kon (monoblok): `prep_times` xaritasi, 92 kundan eski yozuvlar tashlanadi.
- `CafeReport.Prep` (`count, avg_sec, p90_sec, late, slowest_station, slowest_station_avg_sec`):
  `models.SummarizePrep` — o'rtacha yaxlitlangan, p90 "nearest rank", kech = `prep_sec >= late_after_sec`, eng sekin
  bo'lim = nomli bo'limlar ichida o'rtachasi eng kattasi. Kun = `ready_at` ning Toshkent sanasi.

## Testlar
- Rust (`cafe/prep.rs`): hodisa faqat KDS yoqiqda, payload maydonlari, undo + ready = yangi hodisa, kassa "Tayyor" ikki
  chiptaga ikki hodisa, bo'lim aniqlash (yagona / standart / aralash), kunlik xulosa va chegara, `summarize_prep`.
  `local_http/cafe_screens.rs`: `late_sec` javobda. `callbacks/cafe_analytics.rs`, `callbacks/cafe_screens.rs`: matn va
  qadam yordamchilari.
- Go: `models/cafe_prep_test.go` (parse, xulosa, format), `telegram/cafe_report_test.go` (blok), `db/cafe_local_test.go`
  (JSON do'kon: qabul, relay yo'q, eng yangi yutadi, qayta ochilgandan keyin), `db/cafe_pg_test.go` (PostgreSQL, test
  bazasi bo'lsa).
