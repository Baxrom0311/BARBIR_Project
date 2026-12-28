# Bari Biz! SaaS arxitekturasi: multi-tenancy, izolyatsiya, zaxira, sinxronizatsiya

Sana: 2026-12-28. Holat: tadqiqot hujjati (kod o'zgartirilmagan, hech narsa build/run qilinmagan).

Belgilar: **[V]** = manba sahifasida tekshirilgan; **[S]** = faqat qidiruv natijasi (snippet) yoki ikkilamchi manbadan; **[U]** = tekshirilmagan / taxmin / bizning xulosamiz. Kod havolalari `backend/...` yo'li bilan (repo ildizidan).

---

## 1. Hozirgi holat (kod asosida, halol)

### 1.1 Tenant kim va qanday aniqlanadi

- **Tenant = "shop" (do'kon)**, identifikatori oddiy `TEXT` (`shop_id`). Qiymatlari: litsenziya uchun `lic-<hex(HMAC(secret,key))[:32]>`, trial uchun `trial-<server trial id>`, eski yagona-do'kon rejimi uchun `default` (`docs/SYNC_PROTOCOL.md`, `backend/internal/license/types.go`, `backend/internal/db/shop.go`).
- **Model: bitta PostgreSQL bazasi, bitta sxema, har jadvalda `shop_id` ustuni** (shared schema / "pool"). `002_shop_scope.sql` barcha asosiy jadvallarga `shop_id TEXT NOT NULL DEFAULT 'default'` qo'shgan va PRIMARY KEY'ni `(shop_id, id)` ga almashtirgan; FK'lar ham `(shop_id, ...)` kompozit (`sale_items_shop_sale_fk`, `inventory_audit_items_shop_audit_fk`). Keyingi jadvallar (`sync_log`, `devices`, `customers`, `suppliers`, `*_txs`, `pending_*`, `device_sessions` ...) ham `shop_id` bilan yaratilgan (`backend/internal/db/migrations/003..018`).
- Tenant konteksti Go `context` orqali o'tadi: `db.WithShop(ctx, id)` / `db.ShopFrom(ctx)` (`backend/internal/db/shop.go`). **Kontekstda shop bo'lmasa `ShopFrom` `"default"` qaytaradi** — ya'ni "fail-open": unutilgan `WithShop` xato bermaydi, jimgina `default` do'kon ma'lumotiga yoziladi/o'qiladi.
- Har bir SQL so'rov `WHERE shop_id = $1` ni **qo'lda** qo'shadi (masalan `store.go` da ~73 ta `shop_id` uchraydi; `tenant.go`, `analytics.go`, `sessions.go`). **PostgreSQL darajasida majburlash yo'q**: `ROW LEVEL SECURITY`, `current_setting('app.shop_id')`, alohida DB rollari — hech biri yo'q (`grep` natijasi: faqat `set_config('lock_timeout', ...)` bor, `backend/internal/db/devices.go:58`). Server bitta superuser-ga yaqin DB foydalanuvchisi bilan ulanadi [U: live `DATABASE_URL` roli tekshirilmagan].

### 1.2 Tokenlar va autentifikatsiya

`backend/internal/handlers/sessions.go` (`resolveToken`, `requireAuth`):

| Token | Format | Tenant qanday chiqadi | Bekor qilish |
|---|---|---|---|
| Per-device sessiya | `bd1.<session uuid>.<secret>` | `device_sessions` jadvalidan (faqat SHA-256(secret) saqlanadi, constant-time solishtirish) | Ha, `revoked_at` (`008_device_sessions.sql`) |
| Eski per-shop token | `bz1.<b64(shopID)>.<HMAC>` | Token ichidan, stateless HMAC (`backend/internal/license/shoptoken.go`) | Yo'q (faqat butun do'konni registry'da revoke qilish). `LEGACY_SHOP_TOKENS=false` bilan o'chiriladi, default **yoqilgan** |
| Global `SYNC_TOKEN` | env sir | har doim `default` do'kon | Faqat env almashtirish |
| Web kabinet | cookie sessiya (`010_web_sessions.sql`) | `account_shops` orqali; `ownedShop()` begona shop uchun 404 qaytaradi (`backend/internal/handlers/web.go:422`) | Ha |
| Admin | `LICENSE_ADMIN_TOKEN` (bitta global Bearer) | — (barcha litsenziyalar) | Faqat env almashtirish |

- `requireAuth` tokenni shop'ga aylantiradi, `shopBlocked()` bilan litsenziya registry'dan revoke/blokni tekshiradi (30 s kesh), so'ng `db.WithShop` qiladi. Bu yaxshi markaziy nuqta — **barcha tenant API'lari bitta middleware'dan o'tadi**.
- Har do'konga max 20 qurilma (`MaxDevicesPerShop`, `backend/internal/db/devices.go:17`), push 120 so'rov/min/do'kon, 4 MB tana, 500 event/so'rov (`backend/internal/handlers/sync.go`).
- Login/parol: argon2, phone+IP bo'yicha urinish limitlari (`authguard.go`, `auth.go`). Limiterlar **jarayon xotirasida** — bir nechta server nusxasida ishlamaydi.

### 1.3 Litsenziya registry (`licenses.json`)

- `backend/internal/license/store.go`: trial'lar, litsenziyalar, aktivatsiyalar, qurilma fingerprint'lari, per-shop `Profile` (fiskal TIN va h.k.) — **bitta JSON fayl** (`LICENSE_STORE_PATH`, default `%LOCALAPPDATA%/BariBiz/licenses.json`), atomik rename bilan yoziladi, butun holat xotirada, bitta `sync.Mutex`.
- Ed25519 imzolangan tokenlar (`LICENSE_SIGNING_KEY`), POS oflayn tekshiradi; `LICENSE_ENFORCE_SYNC=true` bo'lsa push uchun `X-License-Token` majburiy (default o'chiq). `LICENSE_TRUST_PROXY` — IP'ni proxy header'dan olish.
- Oqibat: tenant "master" ma'lumoti (kim, qaysi tarif, qachon tugaydi) **PostgreSQL'dan tashqarida**, tranzaksion bog'liqlik yo'q, gorizontal kengaytirib bo'lmaydi (2 ta server = 2 ta turli fayl), backup alohida (`docs/ops/baribiz-backup.sh` faylni nusxalaydi).

### 1.4 Qurilma ro'yxati va sync

- `devices (shop_id, device_id)` — birinchi ko'rilganda yoziladi; `device_heartbeats` (017).
- Push: event id = idempotentlik kaliti (desktop UUID v7). `sync_log` ga `ON CONFLICT (shop_id, event_id) DO NOTHING`, `sync_events` ga `ON CONFLICT (shop_id, id) DO NOTHING` (`backend/internal/db/store.go:300-310`). Javobda faqat `accepted_ids` sync hisoblanadi.
- Pull: `sync_log` dan `seq > cursor`. **`seq` — bitta global `BIGSERIAL`** (`003_sync_log.sql`), indeks `(shop_id, seq)`. Ishlaydi, lekin har bir do'kon kursori global ketma-ketlikda "teshikli"; global ketma-ketlik bitta-baza dizayniga bog'lab qo'yadi (sharding/ko'chirishda qayta raqamlash kerak bo'ladi).
- Konflikt qoidalari: zaxira (stock) — **delta** (kommutativ, tartibsiz kelsa ham yaqinlashadi); qarz daftarlari — imzoli delta yig'indisi (`tenant.go: projectLedger`); `product_upsert` — **LWW mijoz soati `updated_at` bo'yicha** (`store.go:362-380`, `WHERE EXCLUDED.updated_at >= products.updated_at`). Mahsulot ma'lumotiga ikki kassa bir vaqtda o'zgartirsa, soati oldinda bo'lgan qurilma yutadi (soat noto'g'ri bo'lsa — xavf). Tartibsiz kelgan eventlar uchun `pending_stock_moves`, `pending_handover_accepts` (015).
- Server ham "event store" (`sync_log`, xom JSONB, abadiy saqlanadi — tozalash/retention yo'q), ham proyeksiya jadvallari (state) — gibrid, bu to'g'ri yo'nalish.

### 1.5 Migratsiyalar

- `backend/internal/db/migrations.go`: 18 ta embed SQL fayl, hammasi idempotent, `schema_migrations` (versiya + checksum), `pg_advisory_lock` bilan bir nechta instansiya xavfsiz. Fayl o'zgarsa qayta qo'llanadi. Bitta sxema bo'lgani uchun migratsiya bir marta ishlaydi (schema-per-tenant bo'lganida N marta kerak bo'lardi).

### 1.6 Zaxira, eksport, o'chirish

- `backend/internal/tenantbackup`: kunlik **per-shop NDJSON.gz** eksport (ixtiyoriy `age` shifrlash), 14 kun saqlanadi; `backend/cmd/tenantrestore` bitta tenantni (istalgan shop id ostiga) tiklaydi (`docs/ops/README.md`). Bu tenant-darajali tiklash va ma'lumot ko'chirish (portability) uchun juda yaxshi asos.
- To'liq `pg_dump` — tashqi skript shabloni (`docs/ops/baribiz-backup.sh`, "run qilinmagan shablon" deb belgilangan). **WAL arxivi / PITR yo'q** — RPO = oxirgi kunlik dump (24 soatgacha) [U: live serverdagi haqiqiy cron tekshirilmagan]. Off-host nusxa — "alohida qadam", avtomatlashtirilmagan.
- **Tenantni o'chirish (offboarding / "unutilish huquqi") funksiyasi yo'q** — faqat testlarda `DELETE ... WHERE shop_id`. `sync_log` abadiy.

### 1.7 Infra va kuzatuv

- Live: bitta VM (Oracle Cloud Frankfurt, arm64, systemd `baribiz`), PostgreSQL shu yerda [S: loyiha deploy yozuvlari va `docs/legal/uz-legal-research-2026-12.md` asosida]. Bitta VM = bitta nosozlik nuqtasi (DB + API + fayllar). Dockerfile bor (scratch image), lekin deploy qo'lda (scp + systemctl).
- Telegram bot **faqat `default` do'kon va bitta `TELEGRAM_OWNER_CHAT_ID`** uchun (`backend/internal/telegram/bot.go:112...624` — barchasi `db.WithShop(..., db.DefaultShop)`). Ya'ni SaaS tenantlari bot xizmatidan foydalana olmaydi.
- Metrikalar/trace yo'q (`prometheus`, `otel`, `sentry` go.mod'da yo'q); faqat `log.Printf`, `/health`, crash telemetriya endpointi, heartbeat Telegram ogohlantirishlari.
- `admin/` — bo'sh. Web (`web/src/pages`: Home, Login, Register, Cabinet, Legal) — do'kon egasi kabineti (sessiyalar, do'kon qo'shish), vendor admin paneli yo'q.

### 1.8 Tenant izolyatsiya testlari

- `backend/internal/handlers/multitenant_test.go`: `TestTwoShopsAreIsolated`, `TestPerShopTokenTamperingAndFallbacks`, `TestPairingHandsOutCallersShopToken`, `TestLicenseEndpointsReturnShopAndSyncToken` — lekin `shopRepo` har shop uchun alohida `LocalStore` (JSON) ishlatadi, ya'ni **haqiqiy SQL so'rovlarini emas, plumbing'ni** tekshiradi.
- `backend/internal/db/store_pg_test.go: TestPostgresTenantIsolation` — haqiqiy Postgres'da bir xil id'lar uch do'konda alohida qolishini tekshiradi (mahsulot, harakatlar). `tenant_pg_test.go`, `sessions_pg_test.go`, `web_pg_test.go` qisman.
- Yo'q: har bir endpoint / har bir repository metodi uchun avtomatik "A do'kon B ni ko'rmaydi" matritsasi; RLS yo'qligi sababli DB-darajasidagi kafolat testi ham yo'q.

### 1.9 Bo'shliqlar (xulosa)

| # | Bo'shliq | Xavf |
|---|---|---|
| G1 | Izolyatsiya faqat ilova kodida (qo'lda `WHERE shop_id`); RLS yo'q | Bitta unutilgan filtr = boshqa do'kon ma'lumoti sizadi |
| G2 | `ShopFrom` kontekstsiz holatda `default` qaytaradi (fail-open) | Fon vazifalari / yangi kodda jim xato |
| G3 | Tenant master-ma'lumoti `licenses.json` da (DB tashqarisida, bitta jarayon) | HA/gorizontal kengayish yo'q, auditsiz, tranzaksiyasiz |
| G4 | Global `SYNC_TOKEN`, `LICENSE_ADMIN_TOKEN`, stateless `bz1` tokenlar | Bekor qilib bo'lmaydigan "master kalit"lar; admin harakatlari kimligi yo'q |
| G5 | PITR/WAL arxivi yo'q, off-host backup avtomatik emas, restore muntazam sinalmaydi | RPO 24 soat, RTO noma'lum |
| G6 | Tenant o'chirish/eksport self-service yo'q; `sync_log` retention yo'q | Qonuniy so'rovlar, disk o'sishi |
| G7 | Audit log (kim qaysi tenant ma'lumotini ko'rdi/o'zgartirdi, ayniqsa vendor/admin) yo'q | Ishonch, nizolar |
| G8 | Noisy neighbour: push limiti bor, lekin `statement_timeout`, per-tenant so'rov/CPU limiti, og'ir analitika uchun alohida replika yo'q | Bitta katta do'kon hammani sekinlashtiradi |
| G9 | Kuzatuv: metrika/trace/alerting yo'q | Muammoni mijoz aytguncha bilmaymiz |
| G10 | Telegram bot faqat bitta egaga; vendor admin paneli yo'q | SaaS operatsiyalari qo'lda |
| G11 | Global `seq`, `TEXT` shop id, in-memory limiterlar va keshlar | Ko'p instansiya / shardingga to'siq |
| G12 | Product LWW qurilma soatiga tayanadi | Noto'g'ri soatli kassa yangi narxni eski bilan bosib ketishi |

**Kuchli tomonlar** (saqlab qolish kerak): kompozit `(shop_id, id)` PK/FK — bir do'kon boshqasining qatorini id yuborib ham bosib keta olmaydi; idempotent push; append-only `sync_log` + proyeksiyalar; delta-asosli zaxira/qarz; per-device bekor qilinadigan sessiyalar; per-tenant shifrlangan eksport va restore vositasi; idempotent, lock bilan himoyalangan migratsiyalar. Bular "shared schema + tenant_id" modeliga to'g'ri tushadi — qayta yozish emas, **mustahkamlash** kerak.

---

## 2. Jahon amaliyoti va variantlar taqqoslashi

### 2.1 Asosiy modellar

- **AWS SaaS Lens** uchta modelni ajratadi [V] https://docs.aws.amazon.com/wellarchitected/latest/saas-lens/silo-pool-and-bridge-models.html :
  - *silo* — har tenantga alohida resurs (masalan, alohida DB); identifikatsiya, onboarding va operatsiyalar baribir umumiy;
  - *pool* — resurslar umumiy;
  - *bridge* — aralash; har xizmat uchun "regulatory profile" va "noisy neighbor" xususiyatlariga qarab tanlanadi.

  Silo eng kuchli izolyatsiya beradi, lekin eng qimmat; pool eng arzon. Katta trafikli mijozlarni silo'ga, qolganlarini pool yoki bridge'ga qo'yish tavsiya etiladi [S] https://aws.amazon.com/solutions/guidance/multi-tenant-architectures-on-aws . Pool'da PostgreSQL izolyatsiyasi uchun RLS talab qilinadi; noisy neighbour muammosi baribir to'liq yo'qolmaydi [S] https://docs.aws.amazon.com/prescriptive-guidance/latest/saas-multitenant-managed-postgresql/pool.html .
- **Azure Architecture Center** (2026-11-16 da yangilangan) [V] https://learn.microsoft.com/en-us/azure/architecture/guide/multitenant/considerations/tenancy-models :
  - "katta sonli mijozlar" uchun umumiy infratuzilma tavsiya qilinadi; har mijozga alohida resurs berish "barqaror bo'lmasligi ehtimoli katta";
  - to'rt model: avtomatlashtirilgan single-tenant, to'liq multitenant, vertikal bo'lingan (umumiy + ba'zi tenantlarga alohida), gorizontal bo'lingan (umumiy ilova, per-tenant DB);
  - tenantlarni joylashuvlar orasida ko'chirish uchun **tenant → deployment xaritasi ("stamps")**;
  - oflayn ishlash uchun "hybrid/edge" alohida ko'rsatilgan;
  - "bir tenant ma'lumoti boshqasiga sizmasligini test qiling".
- **Crunchy Data** amaliy chegaralari [V] https://www.crunchydata.com/blog/designing-your-postgres-database-for-multi-tenancy :
  - DB-per-tenant — "50+ mijoz kutilsa, undan qoching";
  - schema-per-tenant — yuzlab tenant; Citus 12 + PgBouncer bilan "bir necha mingdan oshmasin";
  - umumiy jadvallar + `tenant_id` — millionlab tenant;
  - `tenant_id` har bir jadvalda bo'lsin.
- **Schema-per-tenant muammolari**:
  - ~2000 tenant ≈ 400K jadval / 1.6M indeks [S] https://groups.google.com/g/pgsql.general/c/9OaPMyQjPJ8 ;
  - migratsiya vaqti sxemalar soni bilan birga o'sadi [S] https://medium.com/infinite-monkeys/our-multi-tenancy-journey-with-postgres-schemas-and-apartment-6ecda151a21f ;
  - ~17 000 sxemada autovacuum, backup, katalog lock'lari va upgrade ishdan chiqqan [S] https://www.commandprompt.com/about/success-stories-case-studies/from-unrecoverable-to-under-control-taming-multi-tenant-postgresql-at-17000-schemas/ .
- **Citus**: jadvallar tenant ustuni bo'yicha taqsimlanadi, PK/FK shu ustunni o'z ichiga olishi shart (`PRIMARY KEY (company_id, id)`). Katta tenantni alohida node'ga ko'chirish mumkin (`isolate_tenant_to_new_shard`) [V] https://docs.citusdata.com/en/stable/use_cases/multi_tenant.html . Bizning `(shop_id, id)` kalitlarimiz bu talabga allaqachon mos, ya'ni keyinchalik sharding qilish imkoniyati saqlanib qolgan.
- **Nile** (vendorning o'z da'vosi): ulanishni `nile.tenant_id` sessiya sozlamasi bilan bitta tenantga "qaratadi"; tenantlarni umumiy yoki alohida instansiyaga joylaydi [V] https://www.thenile.dev/docs/tenant-virtualization/tenant-isolation .

### 2.2 PostgreSQL RLS: muhim faktlar va tuzoqlar

- **Rasmiy hujjat** [V] https://www.postgresql.org/docs/current/ddl-rowsecurity.html :
  - superuser va `BYPASSRLS` rollari RLS'ni har doim chetlab o'tadi;
  - jadval egasi ham chetlab o'tadi, agar `FORCE ROW LEVEL SECURITY` yoqilmagan bo'lsa;
  - RLS yoqilib, siyosat yozilmagan bo'lsa, hamma narsa rad etiladi;
  - UNIQUE/PK/FK tekshiruvlari RLS'ni chetlab o'tadi.
- **Tuzoqlar** [V] https://www.bytebase.com/blog/postgres-row-level-security-footguns/ :
  - imtiyozli rol egalik qiladigan VIEW RLS'ni o'tkazib yuboradi (PG15+ da `security_invoker` ishlating);
  - siyosatda `WITH CHECK` bo'lmasa, keyin o'qib bo'lmaydigan qatorni qo'shish mumkin;
  - global UNIQUE boshqa tenantda shu qiymat borligini oshkor qiladi;
  - PERMISSIVE siyosatlar OR bilan birlashadi (cheklash uchun RESTRICTIVE ishlating);
  - bloklangan UPDATE xato bermaydi, jimgina 0 qator qaytaradi;
  - materialized view va eksport barcha tenantlar qatorini ko'chiradi;
  - siyosat ustunlari indekslangan bo'lishi kerak.
- **Ulanish puli (pool)**:
  - Sessiya darajasidagi `SET` (yoki `set_config(..., false)`) PgBouncer transaction rejimida keyingi so'rovga o'tib ketadi. To'g'risi — `SET LOCAL` yoki `set_config(name, val, true)` [S] https://dev.to/wenceslaudev/postgres-rls-multi-tenancy-two-traps-that-silently-disable-your-policies-5gn8 .
  - Transaction rejimida `SET/RESET`, sessiya advisory lock'lari va `LISTEN` ishlamaydi [V] https://www.pgbouncer.org/features.html .
  - **Bizga ta'siri [U]:** migratsiya `pg_advisory_lock` (sessiya lock'i) ishlatadi, shuning uchun u PgBouncer'ni chetlab, to'g'ridan-to'g'ri ulanish orqali ishlashi kerak.
- **Unumdorlik**: siyosatdagi funksiyani `(select ...)` ichiga o'rash kerak (shunda u bir marta hisoblanadi) va siyosat ustunlarini indekslash kerak; katta jadvallarda farq 100 martadan ortiq [S] https://supabase.com/docs/guides/database/postgres/row-level-security-performance . Bizda deyarli barcha indekslar `shop_id` bilan boshlanadi, shuning uchun RLS predikati arzon bo'lishi kutiladi [U: benchmark qilinmagan].

### 2.3 Yirik POS/commerce platformalar

- **Shopify**:
  - "pod" — to'liq izolyatsiyalangan datastore'lardagi do'konlar to'plami. 2015 yilda shop bo'yicha sharding, 2016 yilda pod'lar joriy qilingan. "Sorting Hat" har so'rovni o'z pod'iga yo'naltiradi. Maqsad — bitta nosozlik butun platforma uzilishiga aylanmasligi. Pod Mover pod'ni boshqa DC'ga "bir daqiqada" ko'chiradi [V] https://shopify.engineering/a-pods-architecture-to-allow-shopify-to-scale .
  - Do'konlar shardlarga do'konlar soniga qarab emas, yuk va prognozga qarab joylanadi; ular shardlar orasida Ghostferry bilan ko'chiriladi [S] https://shopify.engineering/mysql-database-shard-balancing-terabyte-scale .
  - **Saboq:** boshidanoq har qatorda shop id bo'lsa va "shop → joylashuv" katalogi yuritilsa, keyinchalik do'konlarni ko'chirish mumkin bo'ladi.
- **Toast** (oflayn rejim):
  - simli ulangan qurilma "local hub" vazifasini bajaradi va yangilanishlarni boshqa qurilmalarga hamda platformaga uzatadi (bitta subnet ichida); oflayn paytda resync o'chiriladi [V] https://doc.toasttab.com/doc/platformguide/platformOfflineModeLocalSync.html ;
  - oflayn chek raqamlari qurilma raqamidan hosil qilinadi [S] https://doc.toasttab.com/doc/platformguide/platformOfflineMode.html ;
  - bizdagi `kassa_no` va LAN `local_http` shunga o'xshash yondashuv.
- **Odoo**: bitta Odoo tizimi ko'p DB'ga xizmat qiladi, ya'ni **har mijozga bitta DB**. DB `dbfilter` (subdomen) orqali tanlanadi [V] https://www.odoo.com/documentation/18.0/administration/on_premise/deploy.html . Odoo.sh backup siyosati bo'yicha faqat forum ma'lumotlari bor va ular bir-biriga zid [S].
- **Square, Lightspeed**: merchant tenancy bo'yicha ochiq muhandislik manbasi topilmadi. Square'ning sharding postlari Cash App haqida [S] https://developer.squareup.com/blog/archive/tags/sharding/ .

### 2.4 Izolyatsiyani testlash

- **Supabase pgTAP namunasi** [V] https://supabase.com/docs/guides/database/postgres/testing-row-level-security :
  - har test `begin; ... rollback;` ichida ishlaydi;
  - `set local role` + claim bilan foydalanuvchi almashtiriladi;
  - `is_empty(update ... returning)` B tenant A qatorini o'zgartira olmasligini isbotlaydi.
- Testni hech qachon superuser nomidan ishga tushirmang [S] https://makerkit.dev/docs/react-router-supabase-turbo/development/database-tests .
- FORCE yoqilgan jadvalda tenant o'rnatilmagan so'rov 0 qator qaytarishi alohida tekshirilsin [S] (yuqoridagi dev.to manbasi).

### 2.5 Zaxira, PITR, DR, shifrlash, audit, noisy neighbour

- **Bitta tenantni tiklash**:
  - Microsoft: umumiy DB'dan bitta tenantni tiklab bo'lmaydi [S] https://learn.microsoft.com/el-gr/azure/azure-sql/database/saas-dbpertenant-restore-single-tenant?view=azuresql .
  - AWS usuli: snapshot vaqtinchalik instansiyaga tiklanadi, kerakli tenant ajratib olinadi va asosiy bazaga birlashtiriladi [S] https://aws.amazon.com/blogs/database/managed-database-backup-and-recovery-in-a-multi-tenant-saas-application .
  - Bizdagi `tenantbackup` NDJSON eksporti shu muammoning arzon yechimi (kunlik aniqlik bilan).
- **PITR vositalari**:
  - WAL-G, pgBackRest, Barman — hammasi fizik backup + PITR beradi [S] https://www.bytebase.com/blog/top-open-source-postgres-backup-solution/ .
  - 2026 yilda pgBackRest'ni qo'llab-quvvatlash to'xtagani haqida blog da'volari bor. Bu **tekshirilmagan** — tanlashdan oldin GitHub'dagi faollikni ko'ring [S] https://dev.to/kunal_d6a8fea2309e1571ee7/pgbackrest-is-no-longer-maintained-3-postgresql-backup-tools-compared-for-production-2026-4p1c .
- **RPO/RTO** (AWS Well-Architected) [S] https://docs.aws.amazon.com/wellarchitected/latest/framework/rel_planning_for_recovery_disaster_recovery.html :
  - backup & restore — RPO soatlarda, RTO ≤24 soat;
  - pilot light — RPO daqiqalarda, RTO o'nlab daqiqalar;
  - warm standby — RTO bundan ham past.
- **Shifrlash**:
  - pgcrypto ustun darajasida shifrlaydi; LUKS faqat o'g'irlangan diskdan himoya qiladi, ishlab turgan tizimga hujumdan emas [V] https://www.postgresql.org/docs/current/encryption-options.html .
  - TDE core PostgreSQL'da yo'q; Percona `pg_tde` faqat o'z distributivida mavjud [S] https://www.percona.com/blog/keep-postgresql-secure-with-tde-and-the-latest-updates/ .
- **Audit**: pgAudit superuser harakatlarini ishonchli audit qila olmaydi va yozuvlar tranzaksiya bilan birga saqlanmaydi. Shuning uchun **ilova darajasida append-only audit jadvali ham kerak** [V] https://github.com/pgaudit/pgaudit .
- **Noisy neighbour**:
  - `statement_timeout` global emas, rol yoki sessiya bo'yicha qo'yilsin; `idle_in_transaction_session_timeout` ham kerak [V] https://www.postgresql.org/docs/current/runtime-config-client.html ;
  - PgBouncer'da `max_db_connections`, `max_user_connections`, `default_pool_size` sozlamalari bor [V] https://www.pgbouncer.org/config.html .

### 2.6 Oflayn-first sync miqyosda

- **Stripe idempotentligi**: birinchi javob saqlanadi va takroriy so'rovda qayta yuboriladi; kalitlar ≥24 soatdan keyin o'chiriladi [V] https://docs.stripe.com/api/idempotent_requests . Bizda event id abadiy saqlanadi (`sync_log` UNIQUE) — bu kuchliroq kafolat, lekin jadval cheksiz o'sadi.
- **Replicache**:
  - server — hakam; har mijoz o'z mutatsiyalarini ketma-ket raqamlaydi; server ularni shu tartibda qo'llaydi va har mijoz uchun "oxirgi qo'llangan raqam"ni saqlaydi, natijada har mutatsiya "aynan bir marta" qo'llanadi [V] https://doc.replicache.dev/concepts/how-it-works ;
  - navbatdan oldin kelgan mutatsiyalarni rad etadi [S] https://doc.replicache.dev/strategies/reset .
- **PowerSync**:
  - default — maydon darajasida LWW, "server qabul qilgan oxirgi yangilanish yutadi" [V] https://docs.powersync.com/handling-writes/handling-update-conflicts ;
  - validatsiya xatosida 4xx qaytarmang, chunki u navbatni to'sib qo'yadi; buning o'rniga eventni qabul qilib, dead-letter jadvalga yozing [S] https://docs.powersync.com/handling-writes/handling-write-validation-errors .
- **Linear**: workspace bo'yicha append-only sync log yuritiladi; mijoz oxirgi id'ni yuboradi va undan keyingi o'zgarishlarni (deltalarni) oladi [S] https://linear.app/blog/rebuilding-delta-sync-read-path . Bu bizning `sync_log` + `cursor` sxemamizning aynan o'zi.
- **Boshqa manbalar**:
  - ElectricSQL endi faqat o'qish yo'lini qamraydi [S] https://electric-sql.com/docs/guides/writes ;
  - HLC (gibrid mantiqiy soat) NTP'ga yaqin qiymat beradi va sababiy tartibni saqlaydi [S] https://www.cse.buffalo.edu//~demirbas/publications/hlc.pdf ;
  - local-first/CRDT [S] https://inkandswitch.com/local-first/ .

### 2.7 Kichik jamoa uchun kuzatuv

- **Vositalar**:
  - OpenTelemetry vendorga bog'liq emas va o'zi backend emas [V] https://opentelemetry.io/docs/what-is-opentelemetry/ ;
  - Loki faqat label'larni indekslaydi, shuning uchun label'lar kam xilli bo'lishi kerak [V] https://grafana.com/docs/loki/latest/get-started/overview/ . Demak, **`shop_id`ni metrika/log label'i qilmang** — uni log matnida saqlang [U].
- **SLO alerting** (99.9% SLO) [V] https://sre.google/workbook/alerting-on-slos/ :
  - 1 soatda xato budjetining 2% sarflansa — darhol ogohlantirish (page);
  - 6 soatda 5% sarflansa — page;
  - 3 kunda 10% sarflansa — ticket.
- **Postgres va xatolar**:
  - `pg_stat_statements` har bir SQL so'rov bo'yicha statistika yig'adi [V] https://www.postgresql.org/docs/current/pgstatstatements.html ;
  - GlitchTip MIT litsenziyali, Sentry API bilan mos va bitta konteynerda ishlaydi (self-hosted Sentry esa ~16 GB RAM talab qiladi) [S] https://betterstack.com/community/comparisons/sentry-vs-glitchtip.md .

### 2.8 O'zbekiston: shaxsiy ma'lumotlar qonuni va hosting

**Qonun tarixi:**
- Asosiy qonun ZRU-547 (2019) [S] https://lex.uz/en/docs/4831939 .
- ZRU-666 (2021-04-15 dan) fuqarolarning shaxsiy ma'lumotlarini faqat O'zbekiston hududidagi texnik vositalarda saqlashni va bazani Davlat reyestrida ro'yxatdan o'tkazishni talab qilgan [V] https://gratanet.com/news/personal-data-of-uzbek-citizens .

**2026 yildagi o'zgarish — ZRU-1125 (2026-03-26):**
- Umumiy lokalizatsiya talabi bekor qilindi. Majburiy ichki saqlash faqat **biometrik, genetik va telekom abonentlari ma'lumotlariga** qoldirildi; reyestr ham faqat shu bazalar uchun [V] https://blackswan.law/insights/legal-alert-of-amendments-to-personal-data-legislation/ .
- Qolgan ma'lumotlar chet elda saqlanishi mumkin, agar quyidagilardan biri bajarilsa: davlat adekvatlik ro'yxatida; standart shartnoma bandlari yoki BCR (korporativ qoidalar) bor; xalqaro standartlarga rioya qilinadi [V] https://beone-uz.com/new-requirements-for-localization-and-cross-border-transfer-of-pd-in-uz-en .
- Kuchga kirish sanasi aniq emas [S] https://kun.uz/ru/news/2026/03/28/xraneniye-nekotoryx-personalnyx-dannyx-za-predelami-uzbekistana-razresheno , [V] https://www.gazeta.uz/en/2026/01/21/data/ .

**Adekvatlik ro'yxati va keyingi aniqliklar:**
- Vazirlar Mahkamasining 415-son qarori: 49 davlat. **Germaniya ro'yxatda**; AQSh faqat EU-US DPF ishtirokchilari uchun; materik Xitoy yo'q. Manbalar: `docs/legal/uz-legal-research-2026-12.md`, https://lex.uz/docs/8369688 , [S] https://kun.uz/en/news/2026/08/04/uzbekistan-approves-49-countries-for-simplified-personal-data-transfers .
- Amaliyotchilar qo'llanmasi (2026-10-14) [V] https://juris.uz/insights/uzbekistan-personal-data-law/ :
  - telekom toifasi tor talqin qilinadi;
  - standart shartnoma bandlari hali e'lon qilinmagan;
  - vakolatli organ nomi aniq emas;
  - jarima moddalari (MJtK 46-2, JK 141-2) hali **eski lokalizatsiya matnida**.
- MJtK 46-2 bo'yicha jarima: 7 / 50 BHM [S] https://ey.com/en_uz/tax-alerts/2021/12/developments-in-the-field-of-protection-of-personal-data .
- **Loyiha (hali qabul qilinmagan)**: chet el bulutida saqlash va chet eldan kirishni tartibga soladi; faqat rozilikning o'zi yetarli asos bo'lmaydi; ma'lumot sizib chiqsa, 24 soat ichida xabar berish shart [V] https://kun.uz/en/news/2026/11/27/uzbekistan-sets-conditions-for-sending-personal-data-to-countries-outside-approved-list-62527 .

**Bizga xulosa [U, yuridik maslahat emas]:**
- Bizdagi ma'lumotlar (ism, telefon, qarz) lokalizatsiya toifalariga kirmasligi ehtimoli katta; Frankfurt hozirgi qoidalarga ko'ra qonuniy.
- Lekin jarima moddalari hali eski matnda va yangi transfer qoidasi kutilmoqda. Shuning uchun **eng past xavf — asosiy bazani O'zbekistonda saqlash**.
- DeepSeek (Xitoy) — alohida zaif nuqta.

**O'zbekistonda hosting:**
- **UzCloud (Uztelecom)** [V] https://uzcloud.uz , https://www.trend.az/casia/uzbekistan/4226878.html :
  - 5 ta Tier III DC, 3 mintaqada;
  - VM/VPS, S3-mos saqlash (3x replikatsiya), managed K8s (99.9% SLA), backup;
  - **managed PostgreSQL "tez kunda"**;
  - misol narx: 2 vCPU / 2 GB = 284 000 so'm/oy, QQS bilan (sahifadagi narx);
  - ISO 27001.
- **Servercore**: Toshkentda zonalar uz-1a/uz-1b, S3 (99.99% SLA), managed PostgreSQL 12–16 [S] https://servercore.com/services/cloud-databases/cloud-databases-postgresql/ , https://www.spot.uz/ru/2025/04/18/servercore-cloud/ .
- **Beeline (fortifAI)**: Nutanix, K8s, S3 [S] https://b2b.beeline.uz/en/events/news/fortifai .
- **Ucell**: o'z DC'si bor, bulut xizmati haqida ma'lumot topilmadi [S] https://www.uzdaily.uz/en/ucell-opens-its-own-data-center-first/ .
- **Yandex Cloud**: O'zbekistonda mintaqasi yo'q, eng yaqini — kz1 (Qozog'iston) [S] https://yandex.cloud/en/blog/posts/2024/04/yandex-cloud-in-kazakhstan .

### 2.9 Variantlar taqqoslash jadvali (1 000–10 000 do'kon uchun)

| Mezon | A. Umumiy sxema + `shop_id` (hozirgi, RLS'siz) | **B. A + RLS (FORCE) + platform roli** | C. Schema-per-tenant | D. DB-per-tenant (Odoo uslubi) | **E. Gibrid/cell: B + tenant katalogi + istisno sifatida alohida DB** |
|---|---|---|---|---|---|
| Izolyatsiya kafolati | Faqat kod (past) | Kod + DB siyosati (o'rta-yuqori) | Sxema darajasida (`search_path` xatosi xavfi bor) | Eng yuqori | B, istisnolar uchun D |
| 5 000 do'konda xarajat | Eng arzon | Eng arzon (+ozgina CPU) [U] | Katalog shishadi, ulanishlar ko'payadi | Eng qimmat (Crunchy: 50+ tenantda qoching) | Arzon; faqat istisnolar qimmat |
| Migratsiya | 1 marta | 1 marta | N marta | N marta + N ta pool | Har cell'da 1 marta |
| Bitta tenantni tiklash | Eksport/qo'lda | `tenantbackup` + PITR'dan ajratib olish | `pg_dump -n` | Eng oson | B kabi |
| Eksport/o'chirish | `WHERE shop_id` | `WHERE shop_id` | `DROP SCHEMA` | `DROP DATABASE` | B kabi |
| Noisy neighbour | Zaif | Zaif (timeout/limit bilan yumshatiladi) | Zaif | Yaxshi | Katta tenantni ko'chirish mumkin |
| Vendor uchun kross-tenant analitika | Oson | Oson | Qiyin | Juda qiyin | O'rta |
| Kichik jamoa uchun ops | Oson | Oson | Og'ir | Juda og'ir | Boshida B kabi |
| Hozirgi koddan masofa | 0 | Kichik | Katta qayta yozish | Katta qayta yozish | B'dan keyin bosqichma-bosqich |
| Bizga mosligi | Yetarli emas | **Hozir uchun eng yaxshisi** | Tavsiya etilmaydi | Faqat korporativ istisno uchun | **Uzoq muddatli maqsad** |

---

## 3. Tavsiya etilgan maqsadli arxitektura va o'tish yo'li

### 3.1 Qaror (qisqa)

**Pool modelini saqlaymiz** — bitta PostgreSQL klasteri, umumiy sxema va `shop_id`. Uni quyidagicha mustahkamlaymiz:
1. **RLS (FORCE)** va egasi bo'lmagan ilova roli;
2. tenant ma'lumotlarini (**control plane**) PostgreSQL'ga ko'chirish;
3. **PITR + off-site** zaxira;
4. **audit**;
5. **kuzatuv**.

Har bir tenant uchun **katalog yozuvi (`tenants.cell`)** qo'shamiz, shunda kelajakda katta yoki maxsus mijozni alohida cell'ga yoki DB'ga ko'chirish mumkin bo'ladi (variant E). Ko'chirish vositasi sifatida mavjud `tenantbackup` eksporti + `tenantrestore` ishlatiladi.

Asoslar:
- Crunchy va Azure ko'p sonli kichik tenant uchun aynan shu modelni tavsiya qiladi;
- kodimiz shu modelga allaqachon qurilgan (kompozit kalitlar, `WithShop`);
- jamoa kichik;
- schema/DB-per-tenant minglab do'konda operatsion yuk bo'ladi.

### 3.2 Maqsadli ko'rinish

```text
                 +------------------- Vendor platformasi (admin/, Vue) -------------------+
                 | tenantlar, tariflar, litsenziyalar, qurilmalar, sog'liq, audit,         |
                 | "break-glass" kirish (sabab bilan), eksport/o'chirish so'rovlari        |
                 +-----------------------------------+-------------------------------------+
                                                     | /api/v1/admin/* (shaxsiy admin akkaunt + 2FA)
Kassa (Rust+SQLite outbox) --push/pull-->  +---------v----------+     +-----------------------+
Telefon (Flutter)          --REST------->  | Go API (N nusxa,   |---->| PgBouncer (tx rejimi) |
Web kabinet (web/)         --cookie----->  |  stateless)        |     +-----------+-----------+
Telegram bot (multi-tenant)------------->  | requireAuth ->     |                 |
                                           | WithTenantTx(shop) |     +-----------v-----------+
                                           +---------+----------+     | PostgreSQL primary    |
                                                     |                | - control: tenants,   |
                                    metrika/log/xato |                |   plans, licenses,    |
                                           +---------v----------+     |   admin_users, audit  |
                                           | Prometheus+Grafana,|     | - data: shop_id + RLS |
                                           | Loki/journald,     |     +---+---------------+---+
                                           | GlitchTip, alert-> |         | WAL stream    | WAL archive (WAL-G/pgBackRest)
                                           | vendor Telegram    |   +-----v-----+   +-----v------------------+
                                           +--------------------+   | Replika   |   | S3 (boshqa DC/mintaqa)|
                                                                    | (analitika|   | + kunlik per-tenant    |
                                                                    |  + DR)    |   |   NDJSON (age)        |
                                                                    +-----------+   +------------------------+
```

### 3.3 Komponentlar bo'yicha aniq tavsiyalar

**A. Izolyatsiya (DB darajasida)**
- Rollar:
  - `baribiz_owner` — migratsiyalar, jadvallar egasi, to'g'ridan-to'g'ri ulanish orqali ishlaydi;
  - `baribiz_app` — `NOBYPASSRLS`, jadvallar egasi emas, faqat DML huquqiga ega;
  - `baribiz_platform` — `BYPASSRLS`, faqat vendor admin, fon eksporti va kross-tenant hisobotlar uchun; har ishlatilishi auditga yoziladi.
- Har bir tenant jadvalida:
  - `ENABLE` + `FORCE ROW LEVEL SECURITY`;
  - siyosat `USING (shop_id = current_setting('app.shop_id', true)) WITH CHECK (shop_id = current_setting('app.shop_id', true))`.
  - `current_setting(..., true)` sozlama yo'q bo'lsa NULL qaytaradi, shunda 0 qator ko'rinadi (fail-closed).
- Go tomonida `db.WithTenantTx(ctx, func(tx) error)` helper'i:
  - `BEGIN; SELECT set_config('app.shop_id', $1, true); ...`;
  - barcha repository metodlari shu helper orqali ishlaydi;
  - tx'siz `pool.Query` faqat platform kodida ruxsat etiladi (linter yoki code review bilan nazorat qilinadi).
- `db.ShopFrom` **fail-closed** bo'ladi: kontekstda shop bo'lmasa `""` va xato qaytaradi, `default` emas. `default` faqat yagona-do'kon (JSON) rejimida qoladi.
- Mavjud `WHERE shop_id = $1` filtrlari **olib tashlanmaydi** (himoyaning ikki qatlami; indekslar ham shundan foydalanadi).
- Global UNIQUE'lar faqat atayin qilinganlar qoladi: `accounts.phone`, `device_sessions.token_hash`. Boshqa barcha unique'lar `(shop_id, ...)` ko'rinishida bo'lishi kerak (hozir shunday).

**B. Control plane (`licenses.json` o'rniga)**
- Yangi jadvallar:
  - `tenants (shop_id PK, kind trial|paid|internal, status active|suspended|deleting|deleted, cell, created_at, deleted_at)`;
  - `plans`, `subscriptions`;
  - `licenses`, `license_activations`, `trials`, `device_fingerprints` — hozirgi JSON tuzilmasi bilan bir xil;
  - `admin_users` (shaxsiy akkaunt, argon2, TOTP);
  - `audit_log`.
- Ma'lumot ko'chirish: bir martalik import vositasi `licenses.json` → jadvallar. Ma'lum muddat ikkala manba ham o'qiladi (dual-read), keyin fayl o'chiriladi.
- `license.Service` interfeysi saqlanib, faqat store qatlami almashtiriladi (`fileStore` → `pgStore`).
- `LICENSE_ADMIN_TOKEN` shaxsiy admin sessiyalari bilan almashtiriladi. Global `SYNC_TOKEN` va `bz1` tokenlar muddat e'lon qilinib o'chiriladi (`LEGACY_SHOP_TOKENS=false`).

**C. Audit**
- `audit_log (id, at, actor_type vendor|owner|device|system, actor_id, shop_id, action, target, ip_masked, reason, meta jsonb)` — append-only: `baribiz_app` faqat `INSERT` qila oladi, `UPDATE/DELETE` yo'q.
- Nimalar yoziladi:
  - vendorning tenant ma'lumotiga har kirishi (majburiy `reason` bilan);
  - litsenziya va tarif o'zgarishlari;
  - sessiyalarni bekor qilish;
  - eksport va o'chirish;
  - narx/qarz kabi muhim o'zgarishlar — ular allaqachon `sync_log` da bor.
- Do'kon egasi o'z audit yozuvlarini web kabinetda ko'radi.

**D. Zaxira va DR**
- **PITR**: WAL-G (yoki faol qo'llab-quvvatlansa pgBackRest) orqali uzluksiz WAL arxivi va haftalik to'liq backup S3-mos saqlashga, **boshqa DC yoki mintaqaga** yoziladi.
- Maqsadlar [U, taklif]: **RPO ≤ 5 daqiqa, RTO ≤ 4 soat** (replika bilan ≤ 30 daqiqa). Kassa oflayn ishlashi va outbox tufayli qisqa server uzilishi savdoni to'xtatmaydi. RPO oynasida yo'qolgan eventlarni kassalar qayta yuborishi mumkin: desktop `synced` outbox qatorlarini 30 kun saqlaydi (`desktop/src/db/outbox.rs: prune_synced_queues`). Lekin server tiklangandan keyin ularni yana `pending` qiladigan mexanizm hozir yo'q. Shuning uchun heartbeat javobiga "oxirgi N soatni qayta push qil" bayrog'ini qo'shish kerak (push idempotent bo'lgani uchun xavfsiz) [U, taklif].
- **Per-tenant kunlik NDJSON** (`tenantbackup`) qoladi. U bitta tenantni tiklash, eksport va cell'lar orasida ko'chirish uchun ishlatiladi.
- **Oylik restore mashqi** (avtomatlashtiriladi): eng so'nggi backup'dan vaqtinchalik instansiyaga PITR qilinadi, `/health` va qatorlar soni tekshiriladi, natija vendor Telegram'iga yuboriladi.
- Shifrlash: disk (LUKS yoki provayder disk shifrlashi), backup'lar `age`/WAL-G shifrlashi bilan, kalitlar serverdan tashqarida saqlanadi. pgcrypto faqat haqiqatan sezgir maydonlar uchun (hozircha bunday maydon yo'q [U]).

**E. Ma'lumot hayot sikli (eksport / o'chirish / retention)**
- **Eksport** (do'kon egasi, self-service): web kabinetdan `tenantbackup` formatida NDJSON + CSV, imzolangan bir martalik havola. Bu ma'lumot ko'chirish huquqi (portability) va vendor almashtirishga tayyorlikni ta'minlaydi.
- **O'chirish**:
  1. `tenants.status = deleting` qo'yiladi va 30 kunlik bekor qilish oynasi boshlanadi;
  2. oyna tugagach, barcha `shop_id` qatorlari partiyalab o'chiriladi;
  3. `status = deleted` (tombstone) qoladi;
  4. backup'lardagi nusxalar retention muddati tugashi bilan yo'qoladi — buni oferta/maxfiylik siyosatida aniq yozish kerak.
- **`sync_log` retention**: hozir abadiy saqlanadi. Taklif:
  - `received_at` bo'yicha oylik partitsiyalash;
  - har do'kon uchun "snapshot cursor" — yangi kassa bootstrap'i `cursor=0` replay o'rniga `restore/snapshot` (allaqachon mavjud) + snapshotdan keyingi log orqali;
  - N oydan eski partitsiyalar arxivga (S3) ko'chiriladi.
  - Event id idempotentligi uchun alohida yengil `seen_event_ids (shop_id, event_id, received_at)` jadvali (masalan, 180 kun) yoki kassaning maksimal oflayn muddatidan uzoqroq oyna kerak bo'ladi.

**F. Noisy neighbour va miqyos**
- `ALTER ROLE baribiz_app SET statement_timeout = '5s'`, `idle_in_transaction_session_timeout = '30s'`; analitika va hisobotlar uchun alohida rol (`30s`) va iloji bo'lsa **replika**.
- Hozirgi per-shop push limiti saqlanadi; GET endpointlar uchun ham per-shop token bucket qo'shiladi; AI kvotalari allaqachon bor.
- PgBouncer (transaction rejimi) API va DB orasida; migratsiya va advisory-lock ishlari to'g'ridan-to'g'ri ulanishda.
- Gorizontal kengayish uchun in-memory holat Postgres'ga (yoki keyinroq Redis'ga) ko'chiriladi: auth limiterlari, `shopCache`, `analyticsCache`, signup holati. Shundan keyin API'ni 2+ nusxada ishlatish mumkin.
- **Hajmni taxminiy baholash [U, faqat mo'ljal]:**
  - farazlar: o'rtacha do'kon kuniga 300–500 event, payload ~1–2 KB;
  - 5 000 do'kon → kuniga ~2.5M event, o'rtacha ~30/s, cho'qqida ~300/s;
  - bu 8 vCPU / 32 GB yagona Postgres uchun odatda yetarli; asosiy xavf — disk o'sishi (`sync_log` kuniga ~2.5–5 GB, JSONB + indekslar bilan), shuning uchun E bandidagi retention majburiy.
  - Haqiqiy sonlar `pg_stat_statements` va jadval o'lchamlaridan o'lchanib, shu baho yangilansin.
- **Cell'lar**:
  - `tenants.cell` ustuni + API'da cell → DSN marshrutizatsiyasi (Shopify "Sorting Hat" analogi). Boshida bitta cell (`c1`).
  - Taxminan 3–5 ming faol do'kon yoki DB CPU >60% doimiy bo'lganda ikkinchi cell ochiladi [U, mo'ljal].
  - Ko'chirish: tenantni read-only qilish → `tenantbackup` eksport → yangi cell'ga import → katalogni almashtirish → kassalar yangi joyga avtomatik o'tadi (token o'zgarmaydi, API marshrutlaydi).

**G. Sync protokoli yaxshilanishlari (kichik, mos keladigan)**
- **Har qurilma uchun ketma-ketlik raqami** (`device_seq`), payloadda ixtiyoriy maydon sifatida. Server qurilma bo'yicha oxirgi raqamni saqlaydi va **bo'shliqlarni** (yo'qolgan eventlarni) aniqlaydi. Rad etmaydi (bizda delta-semantika bor), faqat heartbeat'da ogohlantiradi — Replicache g'oyasidan.
- **`product_upsert` LWW**: mijoz `updated_at` o'rniga HLC yoki "server qabul qilgan vaqt + qurilma soatidagi siljish nazorati" ishlatilsin. Minimal variant: heartbeat'da qurilma soati serverdan >5 daqiqa farq qilsa, ogohlantirish chiqarish va kassada soat xatosini ko'rsatish.
- **Dead-letter**: rad etilgan eventlar `sync_rejected (shop_id, event_id, reason, payload)` jadvaliga yoziladi va kabinet/vendor panelida ko'rinadi (PowerSync tavsiyasi). Mavjud `isolate_failed_batch` (desktop) mantig'i bilan moslashtiriladi.
- Global `seq` hozircha qoladi (cursor faqat monoton o'sishi kerak). Cell'lar ochilganda cursor cell ichida bo'ladi, ko'chirishda esa kassaga `cursor reset` + snapshot beriladi.

**H. Kuzatuv (kichik jamoa uchun minimal to'plam)**
- Go'da `/metrics` (Prometheus client):
  - HTTP so'rov soni va kechikishi (route bo'yicha, `shop_id`siz);
  - push qabul qilingan / rad etilgan eventlar;
  - outbox kechikishi (heartbeat'dagi `pending` yig'indisi);
  - DB pool holati;
  - backup yoshi.
- Prometheus + Grafana (bitta kichik VM), loglar uchun avval journald va keyin Loki; xatolar uchun GlitchTip; Postgres'da `pg_stat_statements`.
- Alertlar vendor Telegram guruhiga yuboriladi:
  - API 5xx SLO burn rate;
  - `/health` tashqaridan tekshiruvi;
  - backup >26 soat eski;
  - WAL arxivi kechikishi;
  - disk >75%;
  - replika lag;
  - "ko'p do'konlarda sync to'xtadi" (heartbeat).
- Per-tenant diagnostika loglarda (`shop_id` matn maydoni) va vendor panelidagi "do'kon sog'lig'i" sahifasida (qurilmalar, oxirgi sync, xatolar).

**I. Vendor va do'kon egasi platformasi**
- `admin/` (Vue 3 + TS + Tailwind, `web/` bilan umumiy komponentlar), `/api/v1/admin/*`:
  - tenantlar ro'yxati va qidiruv, tarif/litsenziya boshqaruvi, to'xtatish;
  - qurilmalar va sessiyalar, sog'liq/heartbeat, so'nggi xatolar;
  - eksport va o'chirish so'rovlari, audit;
  - "tenant nomidan ko'rish" — faqat o'qish, sabab bilan, auditga yoziladi.
- Do'kon egasining web kabineti (`web/`) kengaytiriladi: hisob-kitob/tarif, eksport, o'chirish so'rovi, audit, xodimlar, Telegram ulash.
- **Telegram bot multi-tenant** bo'ladi: kabinetda "Telegramni ulash" deep-link (`/start <bir martalik token>`) orqali `account_telegram_chats (account_id, chat_id)` yaratiladi; buyruqlar chat → akkaunt → do'kon(lar) bo'yicha ishlaydi; `TELEGRAM_OWNER_CHAT_ID` faqat vendor/legacy uchun qoladi.

**J. Hosting**
- Qisqa muddatda: Frankfurt (qonuniy, `docs/legal/uz-legal-research-2026-12.md` va 2.8 bo'lim), lekin **ikkinchi DC'ga off-site backup** qo'shiladi.
- O'rta muddatda (Faza 4): asosiy bazani **O'zbekistonga** ko'chirishni baholash. Sabablar: kechikish, yuridik xavf eng past bo'lishi, mahalliy mijozlar ishonchi.
- Nomzodlar:
  - Servercore Toshkent — managed PostgreSQL bor [S];
  - UzCloud — VM + S3 bor, managed PG "tez kunda" [V]; o'zimiz boshqaradigan Postgres + WAL-G → UzCloud S3.
- DR nusxasi adekvat ro'yxatdagi boshqa davlatda (masalan, Germaniya) yoki O'zbekistondagi ikkinchi mintaqada (UzCloud'da 3 mintaqa bor) saqlanishi mumkin. Tanlov yurist xulosasiga bog'liq.

### 3.4 Bosqichma-bosqich o'tish (hozirgi koddan)

Har bosqich mustaqil yetkaziladi va kassalar bilan orqaga mos keladi (desktop/mobile o'zgarishi minimal).

**Faza 0 — himoya to'siqlari (1–2 hafta)**
1. `ShopFrom` fail-closed qilinadi (`default` faqat `SingleShop` store'da). Telegram bot, backfill va heartbeat alert kabi fon vazifalari shopni aniq uzatadi.
2. `statement_timeout` / `idle_in_transaction_session_timeout` app roliga qo'yiladi; `pg_stat_statements` yoqiladi.
3. WAL arxivi (WAL-G) → off-site S3; `baribiz-backup.sh` live'da ishlashi va off-host nusxa tekshiriladi; birinchi restore mashqi o'tkaziladi va RPO/RTO o'lchanadi.
4. `/metrics` + tashqi uptime tekshiruvi + backup yoshi alerti.
5. Izolyatsiya test matritsasi (Go, haqiqiy Postgres): har repository metodi va har tenant endpointi uchun "A yozadi, B o'qiydi/yangilaydi/o'chiradi → 0 / 404" testlari. Mavjud `TestPostgresTenantIsolation`ni jadval-asosli umumiy testga aylantirish. CI'da ishlaydi (mahalliy build yo'q qoidasiga mos).

**Faza 1 — control plane va admin (3–5 hafta)**
1. Migratsiya 019: `tenants`, `plans`, `subscriptions`, `licenses`, `license_activations`, `trials`, `admin_users`, `audit_log`. Mavjud `shop_id`lar uchun `tenants` qatorlari yaratiladi (`sync_log`, `account_shops`, `licenses.json` dan backfill).
2. `license` paketida `pgStore`; `licenses.json` → DB importi; dual-read davri; keyin fayl faqat arxiv sifatida qoladi.
3. Admin akkauntlar + TOTP, `LICENSE_ADMIN_TOKEN` o'chiriladi; `admin/` MVP (tenantlar, litsenziyalar, qurilmalar, audit).
4. Telegram botni multi-tenant qilish.
5. `LEGACY_SHOP_TOKENS=false` va global `SYNC_TOKEN`dan voz kechish rejasi: qurilmalar `bd1` sessiyasiga o'tganini vendor panelida kuzatish (`noteLegacyToken` loglari asosida).

**Faza 2 — RLS (3–4 hafta, ehtiyotkorlik bilan)**
1. `WithTenantTx` helper; barcha repository metodlari unga o'tkaziladi (har PR'da bitta guruh jadvallar).
2. Rollar: `baribiz_owner` / `baribiz_app` / `baribiz_platform`; server ikki DSN bilan ishlaydi (app va platform).
3. Migratsiya 02x: siyosatlar avval **staging'da**, keyin productionda jadval-jadval: `ENABLE` + `FORCE` + `USING/WITH CHECK`. Boshlash tartibi: kam yoziladigan jadvallar → `products` → `sales`/`sale_items` → `sync_log`.
4. Testlar: izolyatsiya matritsasi **`baribiz_app` roli bilan** ishlaydi; "tenant o'rnatilmagan → 0 qator" testi; `EXPLAIN` bilan indeks ishlatilishi tekshiriladi; unumdorlik regressiyasi (`pg_stat_statements` oldin/keyin).
5. Platform yo'llari (`tenantbackup`, vendor hisobotlari, backfill) faqat `baribiz_platform` orqali va audit bilan.

**Faza 3 — ma'lumot hayot sikli (2–4 hafta)**
1. Self-service eksport (kabinet) va o'chirish oqimi (30 kun → purge → tombstone), audit bilan.
2. `sync_log` partitsiyalash + retention + `seen_event_ids`; yangi kassa bootstrap'i snapshot orqali. `GET /api/v1/restore/snapshot` serverda bor va mobil ilova ishlatadi (`mobile/lib/core/services/api_client.dart`). Desktop hozir `cursor=0` replay'ga tayanadi va `applied_remote_events`ni hech qachon tozalamaydi, shuning uchun desktop uchun snapshot-bootstrap alohida ish [U: to'liq oqim tekshirilmagan].
3. `sync_rejected` dead-letter, `device_seq` bo'shliq detektori, qurilma soati siljishi ogohlantirishi.
4. Maxfiylik siyosati va ofertaga retention, backup va o'chirish muddatlari yoziladi (`docs/legal/*-draft.md`).

**Faza 4 — miqyos va joylashuv (talab paydo bo'lganda)**
1. PgBouncer, API 2+ nusxada (in-memory holat DB'ga ko'chirilgandan keyin), o'qish replikasi (analitika, DR).
2. `tenants.cell` marshrutizatsiyasi; ikkinchi cell; ko'chirish vositasi (`tenantbackup` asosida, read-only oyna bilan).
3. O'zbekistonda hostingga ko'chish: yangi primary → logical replication yoki backup/restore → qisqa read-only oyna → DNS almashtirish. Kassalar oflayn ishlaydi, shuning uchun bir necha daqiqalik uzilish savdoga ta'sir qilmaydi.
4. Korporativ yoki katta mijoz uchun silo (alohida DB/cell) — tarif bilan.

---

## 4. Xavflar va albatta tekshirilishi kerak bo'lgan narsalar

### 4.1 Texnik xavflar

| Xavf | Ehtimol / ta'sir | Yumshatish |
|---|---|---|
| RLS yoqilganda biror yo'l `app.shop_id`ni o'rnatmaydi va 0 qator ko'radi → kassada "mahsulot yo'q" yoki push "muvaffaqiyatli", lekin hech narsa yozilmagan | O'rta / yuqori | `WITH CHECK` INSERT'ni xato bilan to'xtatadi (jim emas); staging + jadval-jadval yoqish; "0 qator ta'sir qildi" metrikasi; izolyatsiya matritsasi testi |
| Pool'da sessiya `SET` tenantni boshqa so'rovga o'tkazib yuboradi | Past (agar faqat `set_config(..., true)` tx ichida ishlatilsa) / juda yuqori | Faqat `WithTenantTx`; sessiya `SET`ni linter bilan taqiqlash; PgBouncer transaction rejimi |
| Ilova roli jadval egasi yoki superuser bo'lib qoladi → RLS umuman ishlamaydi | O'rta (hozirgi DSN roli noma'lum) / juda yuqori | Startup'da tekshirish: `SELECT rolbypassrls, rolsuper FROM pg_roles WHERE rolname = current_user` → true bo'lsa ishga tushmaslik (fail-closed) |
| RLS unumdorlikni pasaytiradi | Past-o'rta | Indekslar `shop_id` bilan boshlanadi; `EXPLAIN` + `pg_stat_statements` oldin/keyin |
| `licenses.json` → DB ko'chirishda trial/litsenziya yo'qoladi yoki ikki marta beriladi | Past / yuqori | Dual-read, import idempotent, ko'chirishdan oldin fayl backup'i, qatorlar sonini solishtirish |
| `sync_log` disk o'sishi | Yuqori (vaqt o'tishi bilan) / o'rta | Partitsiyalash + retention (Faza 3); disk alerti |
| Restore hech qachon sinalmagan backup | Hozir yuqori / juda yuqori | Faza 0 restore mashqi, keyin oyma-oy avtomatik |
| Bitta VM — DB, API va fayllar birga | Yuqori / yuqori | Off-site WAL, keyin replika; RTO o'lchash |
| Product LWW noto'g'ri soatli kassada | O'rta / o'rta (narx xatosi) | Soat siljishi ogohlantirishi, HLC yoki server vaqti |
| Legacy `bz1` va global `SYNC_TOKEN` sizib chiqsa | Past / yuqori (bekor qilib bo'lmaydi) | Faza 1 da o'chirish rejasi, `LEGACY_SHOP_TOKENS=false` |
| In-memory limiter/keshlar bilan 2+ API nusxasi | O'rta / o'rta | Faza 4 dan oldin holatni DB'ga ko'chirish |
| pgBackRest qo'llab-quvvatlanishi noaniq | Noma'lum | WAL-G'ni ko'rib chiqish; tanlashdan oldin repo faolligini tekshirish |

### 4.2 Tekshirilishi shart (must-verify) ro'yxati

1. **Yuridik [U]:**
   - ZRU-1125 / Art. 27-1 ning joriy lex.uz tahririni yurist bilan tasdiqlash;
   - bizning ma'lumotlar (do'kon egasi telefoni, do'kon mijozlarining ism/telefon/qarzlari) "telekom abonenti" toifasiga kirmasligi;
   - Art. 20 bo'yicha reyestrga ro'yxatdan o'tish shart emasligi;
   - MJtK 46-2 / JK 141-2 matni yangilanganmi;
   - chet el bulutiga transfer bo'yicha loyiha (2026-11) qabul qilinganmi va qanday shartlar bilan;
   - vakolatli organ nomi.
2. **Live server [U]:**
   - `DATABASE_URL` qaysi rol bilan ulanadi (superuser/egasimi);
   - `baribiz-backup.sh` haqiqatan cron'da ishlayaptimi va off-host nusxa bormi;
   - `TENANT_BACKUP_DIR` yoqilganmi;
   - disk hajmi va `sync_log` o'lchami;
   - PostgreSQL versiyasi (`security_invoker` uchun 15+ kerak).
3. **Hosting [U]:**
   - UzCloud managed PostgreSQL chiqdimi;
   - Servercore Toshkent managed PG narxi, SLA, PITR imkoniyati va backup joylashuvi;
   - O'zbekiston DC'lari orasidagi tarmoq/egress narxlari;
   - xalqaro kanal (kassa → server) kechikishi Toshkent va Frankfurt uchun (o'lchash kerak).
4. **Miqyos [U]:** do'kon boshiga haqiqiy kunlik event soni va payload o'lchami (`sync_log` dan o'lchanadi), 3.3-F bandidagi baholarni yangilash uchun.
5. **Sync:**
   - desktop uchun snapshot-bootstrap oqimi;
   - server restore'dan keyin qayta push mexanizmi;
   - kassaning maksimal oflayn muddati (bu `seen_event_ids` oynasini belgilaydi).
6. **Manbalar:**
   - [S] belgili da'volar (ayniqsa AWS Prescriptive Guidance sahifalari — tekshiruv paytida 404 qaytardi; PgBouncer + `SET LOCAL`; Supabase RLS unumdorlik raqamlari; pgBackRest holati; Servercore/Beeline ma'lumotlari) qaror qabul qilishdan oldin asl manbadan qayta o'qilsin;
   - Square/Lightspeed/Toast tenancy bo'yicha ochiq manba topilmadi.
7. **Biznes:**
   - tarif modeli (qurilma/do'kon/oy), korporativ "silo" tarifi kerakmi;
   - vendor xodimlari soni va admin rollari (support vs owner);
   - mijozga rasmiy RPO/RTO va'da qilinadimi (SLA).

### 4.3 Birinchi qilinadigan 5 ish (eng yuqori foyda / eng kichik xavf)

1. Restore mashqi va off-site WAL arxivi (G5).
2. `ShopFrom` fail-closed qilish va startup'da DB roli tekshiruvi (G1, G2).
3. Izolyatsiya test matritsasi CI'da (G1).
4. `/metrics` + backup yoshi va disk alertlari (G9).
5. `tenants` jadvali + `licenses.json` importi (G3) — keyingi barcha ishlar (admin panel, audit, cell) shunga tayanadi.

