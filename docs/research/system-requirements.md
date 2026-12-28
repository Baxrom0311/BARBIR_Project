# Bari Biz!: to'liq onlayn tizim uchun dasturiy talablar (2026-12-28)

Bu hujjat talablar hujjati (requirements), kod emas. Maqsad: kassa (Rust/Slint/SQLite), telefon (Flutter), server (Go/PostgreSQL),
Telegram bot va web (Vue) ko'p do'konli SaaS bo'lganda **onlayn qism** nimani bajarishi, qanday sifat ko'rsatkichlariga erishishi va
kichik jamoa buni qanday tartibda qurishi kerakligini aniqlash.

Chegaralar: tenancy arxitekturasi, web back-office paritet, vendor admin/billing va biznes tahlil boshqa parallel tadqiqotlarda
batafsil yoritiladi (`docs/research/` ichidagi tegishli hujjatlar). Bu yerda ular faqat tizim talabi darajasida tilga olinadi.

Belgilar: **[K]** kodda yoki repo hujjatida ko'rildi (build/test ishga tushirilmadi); **[Y]** tashqi manba (ko'pincha qidiruv
xulosasi yoki ikkinchi darajali sahifa, asl hujjat to'liq o'qilmagan); **[N]** tasdiqlanmagan, mening taxminim yoki baholashim.
Raqamli maqsadlar (SLO, RPO va h.k.) taklif, egasi tasdiqlashi kerak. Qidiruvlarda egasi yoki do'kon haqida shaxsiy ma'lumot ishlatilmadi.

---

## 0. Hozirgi holat (qisqa, kod bo'yicha)

- **Sinxron:** outbox (SQLite tranzaksiyasi ichida) -> `POST /api/v1/sync/push` (idempotent, `accepted_ids`), `GET /api/v1/sync/pull`
  (`sync_log`, `seq` kursor, 10 s so'rov) [K: `docs/SYNC_PROTOCOL.md`]. Noma'lum hodisa turi saqlanadi va relay qilinadi [K].
  Restore snapshot (`/api/v1/restore/snapshot`) va har kungi do'kon bo'yicha eksport (`tenantbackup`, ixtiyoriy `age` shifrlash) bor [K].
- **Qurilmalar:** per-device sessiya tokenlari `bd1.*` (bekor qilinadi), heartbeat har ~5 daqiqa, do'konga 20 tagacha qurilma [K].
- **Server:** bitta xost (README bo'yicha linux/arm64; huquqiy hujjatga ko'ra Oracle Cloud Frankfurt) [K], migratsiyalar ichiga
  joylangan (018 ta) [K], CI'da haqiqiy PostgreSQL bilan testlar [K: `ci.yml`].
- **Hisobot va ilova:** `/dashboard/*`, `/reports/today|reorder|forecast`, `/analytics/*`, AI chek skaneri, litsenziya va
  akkaunt endpointlari [K: `openapi.yaml`]. Web hozircha landing + kabinet (`Cabinet.vue`, `Login.vue`) [K].
- **Yo'q (grep bo'yicha):** audit log jadvali, real vaqt push (WebSocket/SSE), 2FA/TOTP, rollar modeli (RBAC) serverda,
  tariflar (entitlements hozir faqat AI limiti) [K]. Fiskal provayder faqat `off`/`mock` [K: `pos-uzbekistan.md`].
- **Audit ochiq bandlari:** `docs/audit/README.md` (5 bosqich). Ba'zilari keyin tuzatilgan (masalan PG CI, imzolangan yangilanish kodi,
  noma'lum hodisa turi). Bu hujjat ularni takrorlamaydi, faqat onlayn tizimga ta'sir qiladiganlarini roadmapga bog'laydi.

---

## 1. Onlayn imkoniyatlar (capabilities)

Segment: O'zbekistondagi kichik va o'rta ichimlik/oziq-ovqat do'konlari, 1-3 kassa, ko'pincha 1 do'kon, ba'zan 2-5 filial,
egasi telefondan boshqaradi, internet beqaror. Ustuvorlik: **MUST** (SaaS sotishdan oldin shart), **SHOULD** (6-12 oy ichida,
raqobat uchun), **COULD** (talab tasdiqlansa). "Holat": bor / qisman / yo'q (kod bo'yicha, [K]).

### 1.1 Real vaqt egasi paneli (owner dashboard)

| # | Imkoniyat | Ustuvorlik | Holat | Izoh |
|---|---|---|---|---|
| D1 | Bugungi tushum, cheklar soni, o'rtacha chek, sof foyda (to'lov turi bo'yicha) | MUST | qisman (`/dashboard/today`, `/reports/today`, bot `/bugun`) | Web va telefonda bir xil formula; formulani bir joyda saqlash (audit money #5) |
| D2 | Har kassa holati: onlayn/oflayn, oxirgi sinxron, kutilayotgan/xato hodisalar, oxirgi zaxira, versiya | MUST | qisman (heartbeat, `/devices`) | Egasiga ko'rinadigan ekran yo'q; web/telefonga chiqarish |
| D3 | Ochiq smenalar, kassir bo'yicha sotuv, kassadagi kutilgan naqd | MUST | qisman (`/shifts`) | Oflayn kassada ochiq smena serverga ko'rinmaydi (audit) |
| D4 | Ma'lumot "qanchalik yangi" belgisi (har kassa uchun "oxirgi ma'lumot 14:32") | MUST | yo'q | Oflayn-birinchi tizimda raqam to'liq emasligini ko'rsatish shart |
| D5 | Real vaqt yangilanish (sahifani yangilamasdan) | SHOULD | yo'q | SSE yoki long-poll; 1000+ do'konda so'rov yukini kamaytiradi (2-bo'lim) |
| D6 | Anomaliya signallari: katta chegirma, ko'p vozvrat, kassa farqi, savatdan o'chirilgan qatorlar | SHOULD | qisman (o'chirilgan qatorlar auditi bor [K: commit d7b7182]) | Qoidalar serverda, xabar Telegramga |

### 1.2 Ko'p do'kon (multi-store)

| # | Imkoniyat | Ustuvorlik | Holat | Izoh |
|---|---|---|---|---|
| M1 | Bir egasi akkauntida bir nechta do'kon, do'kon almashtirgich, jamlangan hisobot | MUST | qisman (`/web/shops`) | Tenancy modeli alohida tadqiqotda; talab: akkaunt -> tashkilot -> do'kon -> qurilma ierarxiyasi |
| M2 | Do'kon bo'yicha xodim va rollar (kassir faqat o'z do'konida) | MUST | yo'q | RBAC (2.4) |
| M3 | Do'konlararo qoldiq ko'rinishi ("bu tovar boshqa filialda bor") | SHOULD | yo'q | Faqat o'qish, server proyeksiyasidan |
| M4 | Filial bo'yicha narx farqi (narx guruhi) | COULD | yo'q | Avval yagona narx, keyin override |

### 1.3 Markaziy katalog va narx boshqaruvi

| # | Imkoniyat | Ustuvorlik | Holat | Izoh |
|---|---|---|---|---|
| C1 | Webda tovar yaratish/tahrirlash -> hamma kassaga tushadi | MUST | qisman (telefon `product_upsert` yuboradi; web yo'q) | 3.3-oqim. Maydon darajasidagi patch (`product_patch`) eskirgan keshni bosib ketmasligi uchun (audit A5) |
| C2 | Ommaviy narx o'zgartirish (foiz, guruh, ta'minotchi bo'yicha), rejalashtirilgan narx (sana bilan) | SHOULD | yo'q | Rejalashtirilgan narx kassada `effective_at` bilan, oflayn ham to'g'ri qo'llanadi |
| C3 | Import/eksport (CSV/XLSX): tovar, qoldiq, mijoz qarzi | MUST | yo'q (audit: eksport yo'q) | Boshqa tizimdan o'tish to'sig'ini pasaytiradi |
| C4 | MXIK/IKPU va qadoq kodi maydonlari | MUST (fiskal uchun) | yo'q | Fiskal provayder bilan bog'liq (`pos-uzbekistan.md` #3) |
| C5 | Narx o'zgarganda yorliq qayta chop etish ro'yxati | SHOULD | yo'q | TSPL bor [K] |
| C6 | Katalog o'zgarishlar tarixi (kim, qachon, eski/yangi narx) | MUST | yo'q | Audit log (2.4) |

### 1.4 Qoldiq ko'chirish (transfer) va ombor

| # | Imkoniyat | Ustuvorlik | Holat | Izoh |
|---|---|---|---|---|
| T1 | Do'kondan do'konga ko'chirish: yuborildi -> yo'lda -> qabul qilindi (farq bilan) | SHOULD (ko'p filiallilar uchun MUST) | yo'q | Yangi hodisa turlari `transfer_out`/`transfer_in`, ikki tomonlama delta; `handover_accept` naqshiga o'xshash [K] |
| T2 | Masofaviy inventarizatsiya natijasini webda ko'rish va tasdiqlash | SHOULD | qisman (telefonda inventarizatsiya [K]) | |
| T3 | Qoldiq tafovut detektori (kassa yig'indisi vs server yig'indisi) | MUST | yo'q | Audit taklifi: `stock_checksum` hodisasi |
| T4 | Yaroqlilik muddati ogohlantirishi | SHOULD | qisman (expiry maydonlari [K]) | Asl Belgisi muddati o'tgan tovarni bloklaydi [Y: kun.uz 2025-10-14] |

### 1.5 Ta'minotchiga buyurtma (purchasing)

| # | Imkoniyat | Ustuvorlik | Holat | Izoh |
|---|---|---|---|---|
| P1 | Min/max asosida "buyurtma ro'yxati" (blok hisobida) | MUST | qisman (`018_min_max_qty.sql`, `/reports/reorder` [K]) | |
| P2 | Ta'minotchi bo'yicha buyurtma loyihasi (PO), Telegram/matn orqali yuborish | SHOULD | yo'q | |
| P3 | Kirimni PO bilan solishtirish, ta'minotchi qarzi | SHOULD | qisman (kirim, `supplier_tx` [K]) | |
| P4 | Sotuv tezligi bo'yicha prognoz ("N kunga yetadi") | SHOULD | qisman (`/reports/forecast` [K]) | |

### 1.6 Mijozlar, sodiqlik, nasiya, SMS/Telegram

| # | Imkoniyat | Ustuvorlik | Holat | Izoh |
|---|---|---|---|---|
| L1 | Nasiya (qarz) daftari, to'lovlar, kassalar orasida yagona balans | MUST | bor (`customer_debt_tx` [K]) | Audit: server qarz hisobi xatosi |
| L2 | Nasiya eslatmasi (Telegram bepul, SMS pullik), mijoz roziligi bilan | SHOULD | yo'q | SMS: Eskiz kabi mahalliy shlyuz (`notify.eskiz.uz`, token auth) [Y: SDK hujjatlari]; narx [N] |
| L3 | Raqamli chek nusxasi Telegramda (fiskal chek o'rnini bosmaydi) | COULD | yo'q | Huquqiy xavf `pos-global.md` #6 |
| L4 | Ball/keshbek sodiqligi (telefon raqami) | COULD | yo'q | Oflayn sarf limiti; ikki kassa bir vaqtda sarflash xavfi |
| L5 | Mijozlar bazasi eksporti va o'chirish (data subject huquqlari) | MUST | yo'q | 2.5 maxfiylik |

### 1.7 Xabarnomalar va ogohlantirishlar

| # | Imkoniyat | Ustuvorlik | Holat | Izoh |
|---|---|---|---|---|
| N1 | Har do'kon o'z Telegram chatini ulaydi (bir nechta qabul qiluvchi, rol bo'yicha) | MUST | qisman (audit A15: bot bitta egaga) | |
| N2 | Signal turlari: past qoldiq, kassa jim > 30 daq, xato hodisalar, Z-hisobot, katta vozvrat, litsenziya tugashi | MUST | qisman (`HEARTBEAT_ALERTS`, `DAILY_DIGEST` [K]) | |
| N3 | Xabar sozlamalari (qaysi signal, qaysi soatda, "jim soatlar") | SHOULD | yo'q | |
| N4 | Yuborish navbati, 429 ni hurmat qilish | MUST | [N] tekshirilmagan | Telegram: bitta chatga ~1 xabar/s, umumiy ~30 xabar/s (pullik broadcast bilan ko'proq) [Y: core.telegram.org/bots/faq]. 10 000 do'konda Z-hisobotlar bir vaqtga to'g'ri keladi: navbat shart |
| N5 | Telefon push (FCM/APNs) | COULD | yo'q | Telegram yetarli bo'lishi mumkin [N] |

### 1.8 Hisobotlar va eksport

| # | Imkoniyat | Ustuvorlik | Holat | Izoh |
|---|---|---|---|---|
| R1 | Sotuv, foyda, tovar, kassir, to'lov turi, davr bo'yicha hisobotlar (web) | MUST | qisman (API bor, web UI yo'q) | |
| R2 | CSV/XLSX eksport, buxgalter uchun oylik paket | MUST | yo'q | |
| R3 | Qoldiq qiymati (tannarxda) va harakat jurnali (`/movements` [K]) | MUST | qisman | |
| R4 | Smena (X/Z) arxivi webda, qayta chop etish PDF | SHOULD | qisman | |
| R5 | Rejalashtirilgan hisobot (har dushanba Telegram/email) | COULD | qisman (kunlik dayjest [K]) | |

### 1.9 Integratsiyalar

| # | Integratsiya | Ustuvorlik | Holat | Talab va manba |
|---|---|---|---|---|
| I1 | **Fiskal provayder** (Davlat reyestridagi virtual kassa/onlayn-KKM) | MUST (naqd qabul qiluvchi uchun qonuniy talab [Y: `pos-uzbekistan.md`]) | yo'q (`mock`) | Provayder tanlovi egasining qarori; adapter interfeysi bor [K]. Oflayn: chek navbatda, qayta urinish, smena yopishda nazorat. Reyestrdan chiqarish xavfi (E-POS misoli [Y]): adapterni almashtiriladigan qilish |
| I2 | **UzQR** | MUST (2026-07-01 dan yuridik shaxslar uchun majburiy [Y: kun.uz, cbu.uz]) | yo'q | Markaziy bank kabinetida API kalit yaratiladi, dinamik QR ga bog'lanadi, kalit kassa dasturi yetkazib beruvchisiga beriladi; har kassaga alohida QR+kalit tavsiya etiladi [Y: KDB qo'llanmasi, daryo.uz]. Ochiq API spetsifikatsiyasi topilmadi [N]. UzQR to'lovida onlayn kassa orqali fiskal chek berilishi shart [Y: cbu.uz]. Komissiya 0,65% (taqsimoti manbalarda farq qiladi) [Y] |
| I3 | **Payme** | SHOULD | yo'q | Merchant API JSON-RPC, `X-Auth` (merchant id + parol), receipts.create/pay/check [Y: norasmiy joyida.github.io hujjati]. Rasmiy hujjat bu qidiruvda topilmadi [N] |
| I4 | **Click** | SHOULD | yo'q | Prepare (action=0) / Complete, `merchant_id`, `service_id`, `secret_key`; `api.click.uz/v2/merchant/`; fiskal ma'lumot yuborish endpointi bor (`.../payment/ofd_data/submit_items`) [Y: docs.click.uz] |
| I5 | **Asl Belgisi** (raqamli markirovka) onlayn tekshiruv | SHOULD (ichimlik majburiyati 2027-04-01 ga ko'chirilgan, UzBev istisno so'ramoqda [Y: kun.uz]) | qisman (lokal `sold_markings` UNIQUE [K]) | Tizim kabinet va "ommaviy API-servislar" orqali ishlaydi; agregatsiya tarkibini tekshirish xizmati bor [Y: buxgalter.uz]. Texnik hujjat topilmadi [N]. Oflayn sotuvni to'xtatmasligi, ixtiyoriy sozlama bo'lishi kerak |
| I6 | **1C eksport** (buxgalteriya) | SHOULD | yo'q | CommerceML 2 (XML) sayt-1C almashinuvida keng, lekin eskirgan deb hisoblanadi; ko'pchilik o'z JSON/REST yoki sodda XLSX ni tanlaydi [Y: infostart.ru, habr]. Taklif: avval buxgalter uchun XLSX/CSV paketi, keyin talab bo'lsa CommerceML yoki EnterpriseData [N] |
| I7 | **Telegram do'kon (Mini App)** | COULD | yo'q | Mini App: Telegram ichida JS interfeys, avtorizatsiya, uchinchi tomon to'lov provayderlari [Y: core.telegram.org/bots/webapps]. Buyurtma kassaga "kutilayotgan buyurtma" sifatida tushadi; qoldiq rezervi |
| I8 | **Yetkazib berish** (Yandex/Uzum Tezkor/Express24 yoki o'z kuryeri) | COULD | yo'q | Segmentimizda talab past [N]; I7 dan keyin |
| I9 | **Ochiq API / webhook** (hamkorlar uchun) | COULD | yo'q | Faqat SaaS barqaror bo'lgach; kalit bilan, rate limit |
| I10 | **Bank terminali** (Uzcard/Humo POS) summani avtomatik uzatish | COULD | yo'q | Model va protokol do'konga bog'liq [N] |

---

## 2. Nofunksional talablar (aniq maqsadlar bilan)

Asosiy tamoyil: **kassa hech qachon serverga bog'liq bo'lmasligi kerak.** Shuning uchun server uchun SLO "sotuv" uchun emas,
"ko'rinish va boshqaruv" uchun belgilanadi. Kassa ichidagi ishonchlilik (pul yo'qolmasligi) alohida va qattiqroq.

### 2.1 Mavjudlik (availability) va SLO

SLO = maqsad foiz; xato byudjeti = 100% - SLO; 99,9% oyiga ~43 daqiqa uzilishga teng [Y: Google SRE workbook, Datadog/InfoQ xulosasi].
Tavsiya etilgan oyna: 28 kunlik siljiydigan [Y: Google Cloud blog].

| Xizmat | 0-1 bosqich (bitta xost) | 2-3 bosqich (HA) | O'lchash |
|---|---|---|---|
| Sinxron ingest (`/sync/push`, `/sync/pull`) | 99,5% (oyiga ~3,6 soat) | 99,9% | 5xx va timeoutsiz javoblar ulushi, tashqi probe |
| Web/telefon API (hisobot, katalog) | 99,5% | 99,9% | shu |
| Login/auth | 99,5% | 99,9% | shu |
| Telegram signallar (yetkazish) | 99% 5 daqiqa ichida | 99% 2 daqiqa ichida | navbat kechikishi |
| Litsenziya yangilash | Kassa oflayn grace bilan ishlaydi, shuning uchun SLO past bo'lishi mumkin: 99% | 99,5% | |
| **Kassa ichida sotuv** | Serverdan mustaqil: server 100% o'chiq bo'lsa ham sotuv ishlaydi (qabul testi) | shu | E2E test "server yo'q" |

Xato byudjeti siyosati: byudjet yarmidan ko'pi sarflansa, yangi funksiya relizlari to'xtaydi, faqat barqarorlik ishlari [Y: SRE workbook
naqshi, bizga moslashtirilgan].

### 2.2 RPO / RTO

| Ob'ekt | RPO (yo'qotish mumkin bo'lgan ma'lumot) | RTO (tiklanish vaqti) | Qanday |
|---|---|---|---|
| Kassada to'langan sotuv | **0** | kassa qayta ishga tushishi < 2 daqiqa | SQLite WAL + `synchronous=FULL` [K: CLAUDE.md] |
| Kassa qurilmasi butunlay yo'qolsa | serverga yetib borgan hodisalar: 0; yuborilmaganlar: oxirgi muvaffaqiyatli push'dan keyingi | yangi kassa < 1 soat | restore snapshot [K], lokal zaxira (Z da `VACUUM INTO` [K]); talab: har kuni zaxira ham Z'siz (audit A13) |
| Server PostgreSQL | 0-1 bosqich: **≤ 15 daqiqa** (hozir kunlik `pg_dump` bo'lsa RPO ~24 soat [K: `docs/ops`]); 2-3: ≤ 1 daqiqa | 0-1: **≤ 4 soat**; 2-3: ≤ 1 soat | WAL arxivlash/PITR (masalan pgBackRest yoki WAL-G [N]), tashqi joyga, shifrlangan |
| Bitta do'kon ma'lumotini tiklash (xato o'chirish) | ≤ 24 soat (kunlik eksport) | ≤ 2 soat | `tenantrestore` [K] |
| Kassalar serverni qisman qayta to'ldirishi | Server yo'qotgan, lekin kassalarda bor hodisalar | | Talab: "re-push" buyrug'i (kassa o'z tarixini qayta yuboradi; idempotentlik buni xavfsiz qiladi) [N] |

### 2.3 Sinxron kechikishi va oflayn davomiyligi

| Ko'rsatkich | Maqsad | Izoh |
|---|---|---|
| Sotuv -> egasi panelida ko'rinishi (kassa onlayn) | p95 ≤ 30 s, p99 ≤ 60 s | Hozir 10 s push sikli + qayta ishlash; D5 bilan ≤ 15 s |
| Web tahriri -> hamma onlayn kassada | p95 ≤ 60 s; SSE/long-poll bilan ≤ 15 s | 3.3-oqim |
| Litsenziya holati o'zgarishi -> kassa | ≤ 1 soat (onlayn bo'lsa); bloklash hech qachon ochiq chekni buzmaydi | 3.4-oqim |
| Qo'llab-quvvatlanadigan oflayn davomiylik | **Sotuv: 30 kun to'liq funksional**; litsenziya grace: kamida 14 kun (egasi qarori) | Outbox 30 kunda ~10 000 hodisa (300 chek/kun) [N] — muammo emas; qayta ulanganda batch'lar bilan ≤ 10 daqiqada to'liq yuborilishi |
| Oflayn paytda cheklangan amallar | aniq ro'yxat: onlayn to'lov (Payme/Click/UzQR tasdig'i), Asl Belgisi onlayn tekshiruv, sodiqlik ballini sarflash (limit bilan), boshqa filial qoldig'i | UI'da "oflayn: bu amal mavjud emas" |
| Qayta ulangandan keyin konvergensiya | Barcha kassa va serverda qoldiq bir xil (T3 detektori bilan tekshiriladi) | |

### 2.4 Xavfsizlik

| Soha | Talab |
|---|---|
| **Standart** | Web/API/telefon uchun **OWASP ASVS 5.0 Level 2** (akkaunt va shaxsiy ma'lumot bor ilovalar uchun odatiy maqsad); landing uchun L1 [Y: owasp.org/ASVS; L2 tavsifi ikkinchi darajali manbalardan]. ASVS 5.0.0 2025-05-30 da chiqqan [Y]. Yiliga bir marta o'z-o'zini baholash jadvali; L3 kerak emas [N] |
| **Autentifikatsiya** | Egasi va menejer: telefon + parol (argon2 bor [K]) + **2FA majburiy** egasi va vendor admin uchun (TOTP; zaxira kodlar; Telegram orqali tasdiq kodi muqobil). SMS OTP faqat tiklash uchun (narx). Sessiyalar ro'yxati va bekor qilish bor [K]. Login urinish limiti bor [K: authguard] |
| **Kassa xodimlari** | PIN faqat kassada; PIN xeshi telefon/webga pull orqali bormasin (audit A12); kassa PIN'i web login emas |
| **RBAC** | Rollar: `owner`, `manager`, `omborchi`, `kassir`, `buxgalter` (faqat o'qish + eksport), `vendor_support` (vaqtli, egasi roziligi bilan, auditlangan kirish), `vendor_admin`. Ruxsatlar matritsasi kodda bir joyda; har endpoint testida rol tekshiruvi. Kassir tannarx/foyda ko'rmaydi (CLAUDE.md qoidasi) serverda ham majburiy |
| **Tenant izolyatsiyasi** | Har so'rov `shop_id`/tashkilot konteksti tokendan olinadi, hech qachon so'rov tanasidan emas. Ikkinchi himoya qatlami sifatida PostgreSQL RLS (`FORCE ROW LEVEL SECURITY`, aks holda jadval egasi siyosatni chetlab o'tadi) [Y: AWS Database Blog, AWS Prescriptive Guidance]. Batafsil: tenancy tadqiqoti |
| **Audit log** | Append-only jadval: kim (user/device), qaysi do'kon, amal, ob'ekt, eski/yangi qiymat, IP, vaqt. Majburiy hodisalar: narx/tannarx o'zgarishi, vozvrat, katta chegirma, PIN tiklash, rol/xodim o'zgarishi, eksport, vendor_support kirishi, litsenziya/tarif o'zgarishi, qurilma bekor qilish. Saqlash: 3 yil [N]. Egasiga webda ko'rinadi |
| **Sirlar** | `/etc/baribiz.env` hozir [K]. Talab: sirlar repo va loglarga tushmaydi; alohida kalitlar (litsenziya imzosi, token HMAC, yangilanish imzosi, backup `age`) [K qisman]; har biriga yozma rotatsiya tartibi (audit A16); keyinchalik bulut Vault yoki `sops`+`age` bilan shifrlangan konfiguratsiya [N]. Yangilanish imzo kaliti oflayn [K: RELEASING.md] |
| **Qurilma ishonchi** | Juftlash: bir martalik qisqa muddatli kod/QR; per-device token (bor); do'kon qurilmalarini webdan ko'rish va bekor qilish; LAN uchun alohida token (audit A11); kassa ilovasi imzolangan (Ed25519, keyin Authenticode); server `min_app_version` bilan juda eski/zaif kassani rad etadi |
| **Transport va tashqi sirt** | Faqat TLS 1.2+; rate limit (push 120/min bor [K]) barcha public endpointlarga; admin endpointlari statik token o'rniga 2FA'li akkaunt; zavisimliklarni skanerlash (`govulncheck`, `cargo audit`, `npm audit`) CI'da |
| **Ma'lumot tinch holatda** | Server diski shifrlangan; backup'lar `age` bilan [K]; kassa DB va zaxiralari hozir ochiq (audit A13): kamida Windows foydalanuvchi ACL, keyinroq DPAPI bilan kalit [N] |

### 2.5 Maxfiylik (O'zbekiston shaxsiy ma'lumotlar qonuni)

Manba: `docs/legal/uz-legal-research-2026-12.md` (shu repo, [K]); asl qonun: ZRU-547, lex.uz/ru/docs/4396428 [Y, o'sha hujjat orqali].

- 2026-03-26 dagi ZRU-1125 tahriridan keyin 27-1-modda: biometrik/genetik/telekom kabi toifalar mahalliy saqlanadi; boshqa ma'lumotlar
  "teng himoya" ro'yxatidagi davlatda saqlanishi mumkin; Germaniya ro'yxatda (VM qarori 415, 2026-07-29) [K: legal hujjat]. Demak Frankfurt
  serveri hozircha past xavf. **Talab:** server mintaqasini ro'yxatdagi davlatdan tanlash; xitoylik AI OCR (DeepSeek) — o'rta xavf, rozilik
  yoki provayderni almashtirish [K: legal hujjat].
- **Rollar:** do'kon o'z mijozlari (nasiya, sodiqlik) ma'lumotining egasi/operatori, biz esa uning nomidan qayta ishlovchi bo'lishimiz
  ehtimol [N: yurist tasdiqlasin]. Shartnomada (oferta) qayta ishlash shartlari bo'limi.
- **Funksional talablar:** mijoz rozilik belgisi (SMS/Telegram eslatmalar uchun alohida), mijoz ma'lumotini eksport va o'chirish (L5),
  Telegram xabarlarida mijoz ismi/telefonini minimallashtirish (legal tavsiya), loglarda shaxsiy ma'lumot yo'q (backup loglari allaqachon shunday [K]).
- **Saqlash muddatlari (taklif):** sotuv va hisob hujjatlari 5 yil [N: buxgalteriya/soliq muddatini yurist tasdiqlasin]; texnik loglar 30 kun;
  IP manzillar 90 kun; crash telemetriya 90 kun; audit log 3 yil; obuna bekor qilingach do'kon ma'lumoti 90 kun saqlanadi (eksport imkoniyati bilan),
  keyin o'chiriladi va backup'lardan rotatsiya orqali (≤ 35 kun) yo'qoladi [N].
- AI bilan shaxsiy ma'lumotni noqonuniy qayta ishlash uchun 2026 dan alohida jarima [K: legal hujjat, gov.uz yangilik]: AI funksiyalari faqat
  foydalanuvchi boshlaganda, oshkor qilingan holda.

### 2.6 Unumdorlik va masshtab (N = 1 000 va 10 000 do'kon)

Faraz [N]: o'rtacha 1,5 kassa/do'kon, 300 chek/kun, 4 qator/chek, sotuv payloadi ~2 KB, pull har 10 s, heartbeat har 5 daqiqa.

| Ko'rsatkich | 1 000 do'kon | 10 000 do'kon |
|---|---|---|
| Qurilmalar | ~1 500 (+ telefonlar) | ~15 000 |
| Bo'sh pull so'rovlari (10 s) | ~150 req/s | ~1 500 req/s |
| Push (eng yomon holat, har 10 s) | ≤ 150 req/s | ≤ 1 500 req/s |
| Sotuv/kun | 300 000 | 3 000 000 |
| `sale_items` qatorlari/yil | ~440 mln | ~4,4 mlrd |
| `sync_log` hajmi/yil (faqat sotuv) | ~220 GB | ~2,2 TB |
| Telegram Z-hisobot cho'qqisi (21:00 atrofida) | 1 000 xabar bir necha daqiqada | 10 000 xabar: ~30 xabar/s chegarasida ≥ 6 daqiqa [Y: Telegram FAQ chegarasi] |

Talablar:
- **API kechikishi:** push/pull p95 ≤ 300 ms, p99 ≤ 1 s server ichida; dashboard so'rovlari p95 ≤ 500 ms; hisobot eksporti (1 yil, 1 do'kon) ≤ 30 s fon ishida.
- **1 000 do'kon:** bitta yaxshi xost (Go + PG) yetadi [N], lekin: `sync_log` va savdo jadvallarini oy bo'yicha partitsiyalash, indekslar `(shop_id, seq)`,
  dashboard uchun oldindan yig'ilgan kunlik agregatlar (har so'rovda `sale_items` ni skanerlamaslik), PgBouncer.
- **10 000 do'kon:** gorizontal API (stateless Go replikalar), PG read-replica hisobotlar uchun, bo'sh pull o'rniga long-poll yoki SSE (so'rovlar soni
  ~10 marta kamayadi [N]), fon ishlar uchun navbat (Telegram, eksport, AI), yangi kassa bootstrap'i `cursor=0` replay emas, snapshot + kursor
  (snapshot bor [K]), eski `sync_log` ni arxivga (masalan 90 kundan eski hodisalar obyekt xotiraga) [N].
- **Noisy neighbor:** har do'konga rate limit (bor), og'ir hisobotlar uchun navbat va timeout; katta mijozni alohida DB'ga ko'chirish imkoniyati (silo) [Y: AWS pool/silo modellari].
- **Yuk testi:** har chorakda 2x kutilgan yuk bilan sintetik kassalar (k6 yoki Go'da yozilgan simulyator) staging'da [N].

### 2.7 Versiyalar mosligi siyosati (kassa <-> server <-> telefon)

| Qoida | Tafsilot |
|---|---|
| Protokol faqat qo'shib boriladi | Yangi maydon ixtiyoriy, default bilan; maydonni o'chirish yoki ma'nosini o'zgartirish faqat yangi hodisa turi/versiyasi bilan [K: hozirgi amaliyot] |
| Server **N-2** kassa minor versiyasini kamida **6 oy** qo'llab-quvvatlaydi | [N: taklif] Kassalar avtomatik yangilanadi, lekin oflayn yoki tarmoqsiz do'konlar orqada qoladi |
| `min_app_version` | Server javobida; undan past kassa sotishda davom etadi, lekin sinxron "yangilang" holatiga o'tadi va egasiga signal boradi; hech qachon sotuvni to'xtatmaydi |
| `X-App-Version` + `X-Protocol-Version` | Har so'rovda (birinchisi bor [K]); server hodisa versiyasiga qarab dekodlaydi |
| Noma'lum hodisa | Saqlanadi va relay qilinadi (server [K]), kassa e'tiborsiz qoldiradi (kassa [K]) |
| Kontrakt testlari | `/contracts` papkasida JSON fixture + schema; Rust, Go, Dart CI'da bir xil fixturelarni o'qiydi (audit target arxitekturasi) |
| Kassa SQLite migratsiyalari | `PRAGMA user_version`, migratsiyadan oldin zaxira, "DB bu exe'dan yangi" tekshiruvi (audit) |
| Server o'chirish o'zgarishlari | Expand -> migrate -> contract; contract faqat hamma qo'llab-quvvatlanadigan kassa versiyalari yangi maydonni ishlatganidan keyin [Y: expand/contract manbalari] |

### 2.8 Kuzatuvchanlik (observability)

- **Loglar:** strukturali JSON (Go `slog`), har so'rovda `request_id`, `shop_id`, `device_id`, `app_version`; shaxsiy ma'lumot va tokenlarsiz. Saqlash 30 kun.
- **Metrikalar (RED + biznes):** so'rovlar/xatolar/kechikish endpoint bo'yicha; sinxron lag (hodisa `created_at` -> `received_at`), har do'kon
  bo'yicha backlog (heartbeat `pending/failed` [K]), jim kassalar soni, Telegram navbat uzunligi, DB hajmi va eng sekin so'rovlar, backup yoshi.
  Prometheus formatida `/metrics` + Grafana (yoki boshqariladigan muqobil) [N].
- **Treys:** OpenTelemetry keyinroq (2-bosqich), push/pull va hisobot yo'llari uchun.
- **Tashqi probe:** `/health` ga boshqa mintaqadan har daqiqada; `/version` endpointi.
- **Ogohlantirishlar:** vendor Telegram kanaliga (do'kon egasiga emas): SLO byudjeti tez yonishi, 5xx > 2% 5 daqiqa, backup > 26 soat eski [K: ops README g'oyasi],
  disk > 80%, sertifikat muddati < 14 kun.
- **Kassa telemetriyasi:** crash hisobotlari bor [K]; talab: ular ham ogohlantirish beradi; "logni yuborish" tugmasi (egasi roziligi bilan).
- **Qo'llab-quvvatlash sahifasi:** har kassa uchun versiya, DB hajmi, oxirgi zaxira, outbox holati, printer profili (audit 7-bo'lim).

---

## 3. Tizim arxitekturasi ko'rinishlari

### 3.1 Kontekst (C4 1-daraja)

```mermaid
flowchart LR
    owner["Do'kon egasi / menejer<br/>(telefon, web, Telegram)"]
    cashier["Kassir<br/>(monoblok)"]
    whs["Omborchi<br/>(telefon)"]
    customer["Xaridor"]
    vendor["Bari Biz! jamoasi<br/>(vendor admin, support)"]

    system(("Bari Biz! tizimi"))

    fiscal["Fiskal provayder<br/>(reyestrdagi virtual kassa)"]
    pay["To'lovlar<br/>UzQR / Payme / Click"]
    asl["Asl Belgisi<br/>(markirovka)"]
    tg["Telegram Bot API"]
    sms["SMS shlyuz"]
    acc["Buxgalteriya<br/>(1C, XLSX)"]

    cashier --> system
    whs --> system
    owner --> system
    vendor --> system
    system --> customer
    system <--> fiscal
    system <--> pay
    system <--> asl
    system --> tg
    system --> sms
    system --> acc
```

### 3.2 Konteynerlar (C4 2-daraja, maqsadli holat)

```mermaid
flowchart TB
    subgraph shop["Do'kon (LAN, internet beqaror)"]
        kassa["Kassa .exe<br/>Rust + Slint + SQLite WAL<br/>outbox, lokal hisobotlar"]
        lan["LAN sinxron server :8080<br/>(kassa ichida)"]
        printer["Xprinter / skaner / tarozi"]
        kassa --- lan
        kassa --- printer
    end

    phone["Telefon ilovasi<br/>Flutter"]
    web["Web panel<br/>Vue 3"]
    tgbot["Telegram bot"]

    subgraph cloud["Bulut (teng himoya ro'yxatidagi mintaqa)"]
        api["API / sinxron xizmati<br/>Go, stateless"]
        worker["Fon ishchilari<br/>signallar, eksport, AI, integratsiyalar"]
        rt["Real vaqt kanali<br/>SSE / long-poll"]
        pg[("PostgreSQL<br/>sync_log, proyeksiyalar,<br/>akkauntlar, litsenziya, audit")]
        obj[("Obyekt xotira<br/>backup, eksport, arxiv")]
        upd["Yangilanishlar kanali<br/>imzolangan exe + manifest"]
        api --> pg
        worker --> pg
        rt --> pg
        worker --> obj
    end

    kassa -- "push/pull HTTPS, Bearer + X-Device-ID" --> api
    kassa -- "yangilanish (Ed25519)" --> upd
    phone --> api
    phone -. "LAN juftlash" .-> lan
    web --> api
    web --> rt
    kassa -. "nudge" .-> rt
    worker --> tgbot
    worker --> ext["Fiskal / UzQR / Payme / Click / Asl Belgisi / SMS"]
```

Izoh: fiskal chek kassadan to'g'ridan-to'g'ri provayderga ketishi kerakmi yoki server orqalimi, provayder API'siga bog'liq [N]. Oflayn ishlash
uchun kassa-provayder yo'li afzalroq ko'rinadi; server faqat holatni kuzatadi.

### 3.3 Oqim: sotuv -> sinxron -> hisobot

```mermaid
sequenceDiagram
    participant K as Kassa (SQLite)
    participant S as API (Go)
    participant DB as PostgreSQL
    participant W as Fon ishchisi
    participant O as Egasi (web/telefon/Telegram)

    K->>K: complete_sale: sale + items + stock delta + outbox (1 tranzaksiya, FULL)
    K->>K: chek chop etish (printer xatosi sotuvni bekor qilmaydi)
    loop har 10 s (onlayn bo'lsa)
        K->>S: POST /sync/push {events}
        S->>DB: per-shop advisory lock, sync_events dedup, proyeksiya, sync_log seq
        S-->>K: accepted_ids
        K->>K: outbox -> synced
    end
    DB-->>W: yangi hodisa (poll yoki NOTIFY)
    W->>DB: kunlik agregatlar, qoldiq chegarasi tekshiruvi
    W->>O: signal (past qoldiq, katta vozvrat) navbat orqali
    O->>S: GET /dashboard/today
    S-->>O: raqamlar + har kassa "oxirgi ma'lumot vaqti"
```

### 3.4 Oqim: web tahriri -> hodisa -> kassalar

```mermaid
sequenceDiagram
    participant U as Egasi (web)
    participant S as API
    participant DB as PostgreSQL
    participant R as Real vaqt kanali
    participant K1 as Kassa 1 (onlayn)
    participant K2 as Kassa 2 (oflayn)

    U->>S: PATCH product {sale_price} + If-Match (versiya)
    S->>S: RBAC + tenant tekshiruvi
    S->>DB: product_patch hodisasi sync_log ga (server vaqti), proyeksiya, audit_log
    S-->>U: 200 + yangi versiya
    DB-->>R: yangi seq
    R-->>K1: "yangi hodisa bor" (nudge)
    K1->>S: GET /sync/pull?cursor
    S-->>K1: product_patch
    K1->>K1: qo'llash (ochiq savatdagi narx o'zgarmaydi)
    Note over K2: oflayn: eski narxda sotishda davom etadi
    K2->>S: qayta ulanganda pull
    S-->>K2: product_patch (va boshqalar seq tartibida)
```

Qoida: narx o'zgarishi oflayn kassada kechikadi; bu kutilgan xatti-harakat va egasiga "K2: oxirgi sinxron 3 soat oldin" ko'rinadi.
Rejalashtirilgan narx (`effective_at`) bu kechikishni kamaytiradi.

### 3.5 Oqim: billing -> litsenziya holati -> kassa

```mermaid
sequenceDiagram
    participant B as Billing (to'lov / qo'lda)
    participant S as API
    participant DB as PostgreSQL
    participant K as Kassa
    participant O as Egasi

    B->>S: to'lov tasdiqlandi / muddat o'tdi (webhook yoki admin)
    S->>DB: subscription holati: active | grace | suspended, entitlements, audit_log
    S->>O: Telegram: "obuna 5 kundan keyin tugaydi"
    K->>S: POST /license/refresh (har soatda, onlayn bo'lsa)
    S-->>K: imzolangan litsenziya tokeni (Ed25519): plan, entitlements, valid_until, grace_until
    K->>K: lokal tekshiruv (soat orqaga surilishi himoyasi)
    alt active
        K->>K: hamma funksiyalar
    else grace
        K->>K: sotuv ishlaydi, banner ko'rsatiladi
    else suspended
        K->>K: ochiq smena yopiladi, yangi sotuv cheklanadi; hisobot va eksport ochiq qoladi
    end
```

Qoida: litsenziya holati hech qachon ochiq chekni yoki to'langan sotuvni buzmasligi, ma'lumotni egasidan yashirmasligi kerak (eksport doim mumkin).
Grace davomiyligi va suspended paytda nima ishlashi — egasining qarori (6-bo'lim).

---

## 4. Kichik jamoa uchun muhandislik amaliyotlari

### 4.1 CI/CD

- Hamma build va test faqat GitHub Actions'da (egasining Mac'i qotadi) [K: README, xotira]. Billing chegarasi CI'ni to'xtatishi mumkin: oylik
  limitni kuzatish va zaxira reja (self-hosted runner ARM serverda) [N].
- PR darvozalari: hozirgilar (gofmt, vet, go test + PG, cargo test Windows, flutter analyze/test, versiya tekshiruvi) [K] + qo'shish:
  `cargo clippy -D warnings`, `cargo fmt --check`, `govulncheck`, `cargo audit`, web `vue-tsc` + vitest, kontrakt testlari, E2E sinxron testi.
- Server CD: `main` ga merge -> arm64 binar artefakt + SHA -> staging'ga avtomatik -> smoke test -> prodga qo'lda tasdiq bilan (bitta tugma), oldingi binar
  `.prev` sifatida saqlanadi (bor [K]).
- Kassa relizi: tag -> CI optimallashtirilgan exe + installer + `.sha256` + `.sig` + manifest (hozir installer CI'dan tashqarida [K]).
- DORA ko'rsatkichlarini oddiy kuzatish: deploy chastotasi, o'zgarish lead time, muvaffaqiyatsiz o'zgarish ulushi, tiklanish vaqti [Y: dora.dev] —
  maqsad emas, trend sifatida.

### 4.2 Muhitlar

| Muhit | Tarkib | Ma'lumot |
|---|---|---|
| dev | CI ichidagi vaqtinchalik PG; lokal emas | sintetik (`cmd/mockseed` [K]) |
| staging | alohida kichik VM + alohida PG + alohida Telegram bot + 1 test kassa (Windows VM yoki zaxira monoblok) + test telefon | sintetik + anonimlashtirilgan nusxa (shaxsiy ma'lumotsiz) |
| prod | asosiy server | haqiqiy |

Har muhitning o'z sirlari, o'z litsenziya kalitlari (staging kassasi prodga ulanmaydi).

### 4.3 DB migratsiyalari siyosati

1. Raqamlangan, ketma-ket fayllar (hozirgi `NNN_name.sql` [K]); `schema_migrations` jadvali va advisory lock (audit backend #9 — holatini tekshirish).
2. Har migratsiya qo'shimcha (expand) bo'ladi; ustun o'chirish/nomini o'zgartirish faqat contract bosqichida, kamida bitta relizdan keyin.
3. Katta jadvalda indeks `CREATE INDEX CONCURRENTLY`, uzoq qulfsiz; backfill partiyalab fon ishida.
4. Har migratsiya staging'da prod hajmiga yaqin nusxada sinaladi; vaqt o'lchanadi.
5. Kassa SQLite: `user_version`, oldin zaxira, faqat qo'shimcha o'zgarishlar; eski exe yangi DB'ni ochishi kerak (rollback uchun).
6. Sinxron payload o'zgarishi = migratsiya: kontrakt fixture'ini yangilash majburiy.

### 4.4 Feature flaglar

- Turlari: release (vaqtinchalik), ops/kill-switch (masalan AI, Asl Belgisi onlayn tekshiruvi, Telegram signal turi), permission/tarif (entitlements)
  [Y: Hodgson, martinfowler.com/articles/feature-toggles.html].
- Saqlash: serverda `feature_flags` (global, tashkilot, do'kon darajasi). Kassaga litsenziya tokeni yoki pull orqali yetadi va lokal keshlanadi
  (oflaynda oxirgi qiymat).
- Qoida: har release flag'ning egasi va o'chirish sanasi bor; flaglar soni oyiga ko'rib chiqiladi. Pul va fiskal mantiqni flag ortida ikki versiyada
  uzoq ushlab turmaslik.

### 4.5 Reliz poyezdlari va halqalar

- **Server:** haftada bir marta (masalan seshanba ertalab), hotfix istalgan vaqtda; juma kechqurun va bayram oldidan reliz yo'q.
- **Kassa:** 2-4 haftada bir minor; halqalar: 0 — egasining o'z do'koni (canary, 48 soat), 1 — 10% do'konlar, 2 — hammasi. Manifestda
  `channel`/foiz maydoni (audit A1 taklifi). Yangilanish ochiq chek yoki to'lov paytida boshlanmaydi [K].
- **Telefon:** do'konlarga APK + keyinroq Play/App Store; server N-2 telefon versiyasini ham qo'llab-quvvatlaydi.
- `CHANGELOG.md` har relizda; egasiga o'zbekcha qisqa "nima yangi" Telegram orqali.

### 4.6 Test piramidasi

| Daraja | Nima | Qayerda |
|---|---|---|
| Unit | pul/blok-dona matematikasi, stock qoidalari, parserlar (GS1) | Rust, Go, Dart |
| Golden vektorlar | bir xil JSON misollar (chek jami, chegirma, qaytarish, kg) uch tilda bir xil natija | `/contracts` |
| Kontrakt | har hodisa turi uchun fixture -> Rust serialize == Go decode == Dart decode | CI |
| Integratsiya | Go + haqiqiy PG (bor [K]), SQLite migratsiya zanjiri | CI |
| **E2E sinxron** | UI'siz kassa yadrosi (Rust kutubxona) + Go server + PG bitta CI ishida. Ssenariylar: 3 kun oflayn keyin ulanish; ikki kassa bir tovarni sotadi; bir hodisa ikki marta push; `handover_accept` tartibsiz; server o'chiq paytida sotuv; versiya farqi (eski kassa fixture'lari yangi serverga); restore snapshot bilan yangi kassa; qoldiq konvergensiyasi tekshiruvi | CI (Linux + Windows) |
| Yuk | sintetik 1 000 / 10 000 kassa simulyatori | staging, chorakda |
| Qo'lda qabul | canary do'kon chek-list: sotuv, vozvrat, Z, printer, yangilanish | har kassa relizi |

### 4.7 Hodisalarga javob (incident response)

- Daraja: **SEV1** — ko'p do'konda ma'lumot yo'qolishi yoki noto'g'ri pul hisobi, kassa ishga tushmaydi; **SEV2** — sinxron/web uzilgan (kassalar sotadi);
  **SEV3** — bitta funksiya yoki bitta do'kon.
- Kim: navbatchi telefoni (kichik jamoada egasi + 1 dasturchi), SEV1 da 15 daqiqada javob [N].
- Kanal: vendor Telegram kanali; do'konlarga holat xabari (bot orqali) SEV1/2 da.
- Runbooklar: server tiklash, DB PITR, kassani qayta o'rnatish va restore, kalit rotatsiyasi, yomon reliz orqaga qaytarish (server `.prev`, kassa `BariBiz_prev.exe` [K]).
- Har SEV1/2 dan keyin 5 kun ichida aybsiz postmortem (nima bo'ldi, ta'sir, sabab, harakatlar) `docs/incidents/` da.

### 4.8 Zaxira mashqlari

- Har oy: bitta do'konni kunlik eksportdan staging'ga `tenantrestore` bilan tiklash va sotuvlar soni/qoldiqni solishtirish.
- Har chorak: to'liq PG ni PITR bilan boshqa xostga tiklash, vaqtni o'lchash (RTO tekshiruvi).
- Har chorak: kassa zaxirasidan tiklash va restore snapshot bilan yangi kassa (canary do'kon kassasining nusxasida).
- Backup yoshi monitoringi (> 26 soat signal) va tashqi nusxa (boshqa provayder/mintaqa) [K: ops README tavsiyasi].

### 4.9 Hujjatlar

- ADR (arxitektura qarorlari) `docs/adr/NNN-*.md`: har katta qaror (tenancy, real vaqt kanali, fiskal yo'l) bitta sahifa.
- `openapi.yaml` yagona API manbai; CI'da endpointlar va spetsifikatsiya mosligi tekshiruvi [N].
- `SYNC_PROTOCOL.md` har yangi hodisa turi bilan yangilanadi (PR shabloni chek-list).
- Runbooklar `docs/ops/`, qo'llab-quvvatlash qo'llanmasi (tez-tez muammolar: printer, sinxron, PIN).
- Foydalanuvchi qo'llanmasi o'zbekcha (`docs/smena-qollanma.md` kabi [K]).

---

## 5. Ustuvor roadmap (epiklar)

Mehnat: S = bir necha kun, M = 1-3 hafta, L = 1 oy+ (bitta dasturchi + AI yordami taxmini [N]).

### 0-bosqich: poydevor (pullik SaaS'dan oldin, ~1-2 oy)

| Epik | Mazmun | Bog'liqlik | Mehnat |
|---|---|---|---|
| E0.1 Audit P0/P1 yopilishi | `docs/audit/README.md` 1-2 bosqichdagi ochiq bandlar (ma'lumot yo'qolishi, pul formulalari, LAN token, litsenziya reestri PG'da) | — | M-L |
| E0.2 Tenant izolyatsiya asoslari | akkaunt/tashkilot/do'kon modeli, kontekst tokendan, izolyatsiya testlari, RLS (tenancy tadqiqoti bo'yicha) | E0.1 | L |
| E0.3 RBAC + audit log | rollar matritsasi, `audit_log` jadvali, majburiy hodisalar | E0.2 | M |
| E0.4 2FA | TOTP egasi va vendor admin uchun, zaxira kodlar | E0.3 | S-M |
| E0.5 Backup/PITR va mashq | WAL arxiv, tashqi nusxa, birinchi tiklash mashqi | — | M |
| E0.6 Observability minimum | `/metrics`, `/version`, tashqi probe, vendor signal kanali, backlog/lag metrikasi | — | M |
| E0.7 Versiya siyosati | `min_app_version`, `X-Protocol-Version`, kontrakt fixturelari | — | M |
| E0.8 Staging muhiti | VM + test kassa + CD pipeline | E0.6 | M |

### 1-bosqich: onlayn qiymat (birinchi 10-50 pullik do'kon, ~2-3 oy)

| Epik | Mazmun | Bog'liqlik | Mehnat |
|---|---|---|---|
| E1.1 Web back-office: katalog | tovar CRUD, ommaviy narx, `product_patch`, import/eksport CSV/XLSX | E0.2, E0.3 | L |
| E1.2 Web hisobotlar + eksport | R1-R4, buxgalter XLSX paketi | E0.2 | M |
| E1.3 Kassa holati paneli | D2, D4, support sahifasi | E0.6 | M |
| E1.4 Per-do'kon Telegram va signal sozlamalari | N1-N4, yuborish navbati | E0.2 | M |
| E1.5 Billing -> litsenziya holati | active/grace/suspended, imzolangan token, entitlements (billing tadqiqoti bo'yicha) | E0.2 | M-L |
| E1.6 E2E sinxron test to'plami | 4.6 ssenariylari | E0.7 | M |
| E1.7 Fiskal provayder (birinchi) | adapter, oflayn navbat, qaytarish cheki, MXIK maydonlari | egasining provayder qarori, E0.1 | L |
| E1.8 UzQR to'lov turi | avval qo'lda tasdiq + hisobotda alohida; keyin API kalit bilan dinamik QR | E1.7 (fiskal chek), bank/MUNIS hujjati | S / L |

### 2-bosqich: ko'p do'kon va masshtab (50-1 000 do'kon, ~3-4 oy)

| Epik | Mazmun | Bog'liqlik | Mehnat |
|---|---|---|---|
| E2.1 Ko'p filial | jamlangan hisobot, do'konlararo qoldiq, filial rollari | E0.2, E1.2 | M |
| E2.2 Transfer | `transfer_out/in` hodisalari, yo'lda holati | E2.1, E1.6 | M-L |
| E2.3 Ta'minotchi PO | buyurtma loyihasi, Telegram yuborish, kirim bilan solishtirish | E1.1 | M |
| E2.4 Real vaqt kanali | SSE/long-poll, kassaga nudge, dashboard jonli | E0.6 | M |
| E2.5 Masshtab ishlari | partitsiyalash, agregatlar, PgBouncer, fon navbati, snapshot bootstrap | E0.6, yuk testi | L |
| E2.6 Qoldiq tafovut detektori | `stock_checksum`, signal | E1.6 | M |
| E2.7 Payme/Click | to'lovni kassada tasdiqlash (onlayn), fiskal ma'lumot | E1.7 | M-L |
| E2.8 Nasiya eslatmalari | Telegram bepul, SMS ixtiyoriy, rozilik | E1.4 | M |

### 3-bosqich: kengaytma (1 000+ do'kon)

| Epik | Mazmun | Bog'liqlik | Mehnat |
|---|---|---|---|
| E3.1 HA infratuzilma | 2+ API replika, PG replika/failover, 99,9% SLO | E2.5 | L |
| E3.2 Asl Belgisi onlayn | operator API kirishi bilan; ixtiyoriy | operator hujjati, qonun holati | L |
| E3.3 1C integratsiya | CommerceML/EnterpriseData yoki REST, talab bo'yicha | E1.2 | M-L |
| E3.4 Sodiqlik | ball/keshbek, oflayn limit | E2.8 | L |
| E3.5 Telegram do'kon (Mini App) + yetkazish | buyurtma -> kassa, rezerv | E2.4, E2.7 | L |
| E3.6 Ochiq API/webhook | hamkorlar | E0.3, E3.1 | M |

```mermaid
flowchart LR
    E01[E0.1 Audit P0/P1] --> E02[E0.2 Tenancy]
    E02 --> E03[E0.3 RBAC+audit] --> E04[E0.4 2FA]
    E06[E0.6 Observability] --> E08[E0.8 Staging]
    E07[E0.7 Versiya siyosati] --> E16[E1.6 E2E testlar]
    E02 --> E11[E1.1 Web katalog]
    E03 --> E11
    E02 --> E12[E1.2 Hisobot/eksport]
    E02 --> E15[E1.5 Billing->litsenziya]
    E01 --> E17[E1.7 Fiskal]
    E17 --> E18[E1.8 UzQR]
    E17 --> E27[E2.7 Payme/Click]
    E12 --> E21[E2.1 Ko'p filial] --> E22[E2.2 Transfer]
    E16 --> E22
    E06 --> E24[E2.4 Real vaqt]
    E06 --> E25[E2.5 Masshtab] --> E31[E3.1 HA]
```

---

## 6. Asosiy xavflar va egasidan kerak qarorlar

### 6.1 Xavflar

| # | Xavf | Ta'sir | Kamaytirish |
|---|---|---|---|
| X1 | Tenant izolyatsiyasi xatosi (bir do'kon boshqasining ma'lumotini ko'radi) | Ishonch va huquqiy | E0.2: kontekst tokendan, RLS ikkinchi qatlam, har endpointga izolyatsiya testi |
| X2 | Fiskal talab: reyestrdan chiqqan provayder yoki noto'g'ri MXIK — do'konga jarima [Y: 20 mln so'm, `pos-uzbekistan.md`] | Mijoz yo'qotish | Almashtiriladigan adapter, provayderni reyestrdan tekshirish, fiskal da'voni faqat integratsiyadan keyin |
| X3 | Bitta server xosti va bitta odam — SPOF | Sinxron/web uzilishi (sotuv to'xtamaydi) | PITR, runbook, ikkinchi odamga kirish, 2-3 bosqichda HA |
| X4 | Yangilanish zanjiri hujumi yoki yomon reliz hamma kassaga | Butun mijoz bazasi | Ed25519 imzosi (kalitni yoqish — egasining qadami [K: RELEASING.md]), halqali reliz, avto-rollback [K] |
| X5 | Sinxron semantik xatolar (qoldiq/qarz farqi) masshtabda ko'payadi | Pul hisobi noto'g'ri | E2E testlar, kontrakt testlar, tafovut detektori |
| X6 | Tartibga solish o'zgarishi (Asl Belgisi ichimliklar, UzQR, shaxsiy ma'lumot 27-1 talqini) | Qayta ishlash | Flag ortida ixtiyoriy funksiyalar, yuristni chorakda tekshirish |
| X7 | To'lov/fiskal/marking API hujjatlari ochiq emas [N] | Muddat noaniq | Shartnoma bosqichida API kirishini talab qilish; erta prototip |
| X8 | GitHub Actions billing bloki — reliz to'xtaydi [K: xotira] | Hotfix kechikadi | Limit monitoringi, self-hosted runner zaxirasi |
| X9 | Xitoylik AI OCR bilan shaxsiy ma'lumot uzatish [K: legal] | Jarima, obro' | Rozilik yoki provayderni teng himoya mintaqasiga almashtirish |
| X10 | 10 000 do'konda bo'sh pull va `sync_log` o'sishi | Xarajat va sekinlik | E2.4, E2.5, arxivlash |

### 6.2 Egasidan kerak qarorlar

1. **SLO va RPO/RTO maqsadlari:** 0-1 bosqich uchun 99,5% / RPO 15 daqiqa / RTO 4 soat qabul qilinadimi? (Xarajat: PITR xotirasi, tashqi backup.)
2. **Oflayn siyosati:** litsenziya grace necha kun (taklif 14-30)? Obuna to'xtaganda kassa nima qila oladi (taklif: sotuv cheklanadi, hisobot va eksport ochiq)?
3. **Fiskal provayder:** qaysi reyestrdagi virtual kassa, shartnoma va API hujjatini kim oladi; fiskallashni kassa to'g'ridan-to'g'rimi yoki server orqalimi.
4. **To'lovlar ketma-ketligi:** UzQR (majburiy) birinchimi, Payme/Click keyinmi; qaysi bank orqali.
5. **Asl Belgisi:** ichimliklar uchun majburiyat aniqlanguncha onlayn tekshiruvni kechiktirishga rozimi.
6. **Server mintaqasi va provayderi:** Frankfurt'da qolish (teng himoya ro'yxati) yoki mahalliy DC (kechikish yaxshiroq, lekin narx/ishonchlilik [N]).
7. **2FA usuli:** TOTP ilova yoki Telegram tasdiq kodi (do'kon egalari uchun qulaylik vs xavfsizlik).
8. **Ma'lumot saqlash muddatlari:** 5 yillik savdo arxivi va obuna tugagach 90 kun — yurist bilan tasdiqlash.
9. **Support kirishi:** vendor xodimi do'kon ma'lumotini ko'rishi uchun har safar egasi roziligi kerakmi (taklif: ha, vaqtli va auditlangan).
10. **Yangilanish imzosi kaliti:** `UPDATE_SIGNING_KEY` ni yaratish va yoqish (RELEASING.md dagi qadamlar) — pullik do'konlardan oldin.
11. **Jamoa:** navbatchilik (kim tunda javob beradi), ikkinchi odamning prod kirishi.
12. **AI OCR provayderi:** DeepSeek'da qolish (rozilik bilan) yoki teng himoya mintaqasidagi provayderga o'tish.

---

## Manbalar

Ichki (repo, [K]): `README.md`, `CLAUDE.md`, `docs/SYNC_PROTOCOL.md`, `docs/RELEASING.md`, `docs/ops/README.md`, `docs/audit/README.md`,
`docs/audit/architecture.md`, `docs/research/pos-global.md`, `docs/research/pos-uzbekistan.md`, `docs/research/pos-opensource.md`,
`docs/legal/uz-legal-research-2026-12.md`, `backend/api/openapi.yaml`, `.github/workflows/ci.yml`, `backend/internal/entitlements/entitlements.go`.

Tashqi ([Y], asosan qidiruv xulosalari; aniq raqamlardan oldin asl sahifani qayta o'qing):
- OWASP ASVS: https://owasp.org/www-project-application-security-verification-standard/ , https://github.com/OWASP/ASVS , https://softwaremill.com/whats-new-in-asvs-5-0/
- Google SRE, SLO va xato byudjeti: https://sre.google/workbook/implementing-slos/ , https://cloud.google.com/blog/products/devops-sre/how-to-design-good-slos-according-to-google-sres/ , https://www.infoq.com/news/2018/07/google-explains-sre
- DORA: https://dora.dev/guides/dora-metrics-four-keys
- Expand/contract migratsiyalar: https://wiki.openstack.org/wiki/NoDowntimeDBMigrations , https://www.prisma.io/docs/orm/prisma-migrate/workflows/expand-and-contract , https://www.red-gate.com/hub/product-learning/flyway/shared-database-blue-green-deployments/
- Feature flaglar: https://martinfowler.com/articles/feature-toggles.html
- PostgreSQL RLS multi-tenant: https://aws.amazon.com/blogs/database/multi-tenant-data-isolation-with-postgresql-row-level-security , https://docs.aws.amazon.com/prescriptive-guidance/latest/saas-multitenant-managed-postgresql/rls.html , https://docs.aws.amazon.com/prescriptive-guidance/latest/saas-multitenant-managed-postgresql/pool.html
- Telegram: https://core.telegram.org/bots/faq , https://core.telegram.org/bots/webapps , https://grammy.dev/advanced/flood
- UzQR: https://kun.uz/en/news/2026/06/23/uzbekistan-rolls-out-mandatory-qr-payment-system-charging-merchants-on-each-transaction-a21a28 , https://kun.uz/news/2026/07/03/ozbekistonda-uzqr-tizimi-ishga-tushdi-asosiy-savollarga-javoblar-3dab63 , https://cbu.uz/uz/press_center/news/4038001/ , https://www.kdb.uz/storage/sample-forms/July2026/9FsQjQVcAbce8wQ9loEX.pdf , https://daryo.uz/aRZFX1BDg , https://www.ipotekabank.uz/en/business/acquiring/qr-code/
- Payme (norasmiy): https://joyida.github.io/payme/api/subscribe-api.html , https://joyida.github.io/payme/guides/receipt-management.html
- Click: https://docs.click.uz/en/?p=55 , https://docs.click.uz/en/?p=161 , https://docs.click.uz/en/?p=12
- Asl Belgisi: https://buxgalter.uz/ru/publish/doc/text191823_mobilnoe_prilojeniya_dlya_proverki_vladelca_tovara_v_asl_belgisi_uzbekistan , https://gov.uz/ru/soliq/activity_page/raqamli-markirovka , https://kun.uz/en/news/2026/12/23/uzbev-urges-government-to-exempt-bottled-water-and-beverages-from-mandatory-digital-labeling-66095 , https://kun.uz/en/news/2025/10/14/uzbekistan-introduces-automatic-system-to-stop-sales-of-expired-products
- SMS (Eskiz, SDK hujjatlari): https://pypi.org/project/eskiz-sms/ , https://npmjs.com/package/eskiz-sms
- 1C / CommerceML: https://infostart.ru/public/2850464/ , https://infostart.ru/public/512421/ , https://habr.com/en/companies/intervolga/articles/562332

## Noaniqliklar

- Unumdorlik jadvalidagi barcha raqamlar faraz asosidagi baholash [N]; haqiqiy do'kon statistikasi bilan yangilash kerak.
- Payme, UzQR, Asl Belgisi va fiskal provayderlarning rasmiy texnik API hujjatlari bu tadqiqotda topilmadi yoki to'liq o'qilmadi.
- Kod holati grep va hujjatlar asosida; har bir "yo'q" belgisi to'liq tekshirilmagan (masalan migratsiya versiya jadvali, Telegram per-shop holati).
- Saqlash muddatlari va qayta ishlovchi/operator rollari yurist tasdig'ini talab qiladi.
