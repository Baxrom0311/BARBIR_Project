# Vendor admin panel va obuna to'lovlari: tadqiqot va loyiha (2026-12-28)

Maqsad: "Bari Biz!" sotuvchisi (vendor) sotilgan **har bir** do'kon, kassa va telefonni ko'rib, boshqarib turishi uchun admin panel,
obuna (tarif) va to'lovlar tizimi. Asosiy shior: **hech bir mijoz yo'qolmasin**.

Bu hujjat yuridik maslahat emas. Kod o'zgartirilmadi, hech narsa build yoki ishga tushirilmadi.

Belgilar:
- **[T]** tasdiqlangan: manba sahifasi o'qildi (URL berilgan). Sahifalar avtomatik o'quvchi (WebFetch) orqali o'qilgan, shuning uchun
  muhim joylarni inson qayta o'qishi kerak.
- **[Q]** qisman tasdiqlangan: rasmiy bo'lmagan manba (SDK, uchinchi tomon hujjati, yangiliklar) yoki sahifa to'liq o'qilmagan.
- **[N]** tasdiqlanmagan: manba topilmadi yoki mening xulosam. Ishonishdan oldin tekshiring.
- **[KOD]** repozitoriydagi kodga asoslangan (fayl yo'li berilgan).

---

## 1. Hozirgi holat (backend kodidan)

### 1.1 Litsenziya reyestri [KOD]

Fayllar: `backend/internal/license/*.go`, `backend/internal/handlers/license.go`, `backend/cmd/licensetool/main.go`.

- **Saqlash joyi: bitta JSON fayl** (`LICENSE_STORE_PATH`, standart `<data>/licenses.json`), PostgreSQL emas. Ichida ikki ro'yxat:
  `trials[]` va `licenses[]`. Atomik yozish (tmp + rename). Buzilgan fayl bilan server ishga tushmaydi (to'g'ri qaror).
- **Sinov (trial)**: `TrialDays = 15`. Server soatni o'zi boshqaradi: qurilma barmoq izi (machine_guid, bios, cpu, disk, mac
  SHA-256 xeshlari, kamida 2 ta) ro'yxatga olinadi; qayta o'rnatish yangi sinov bermaydi. Bitta IP dan 30 kunda 3 tadan ortiq yangi
  sinov rad etiladi (Telegram ogohlantirish bilan). Telefon+parol bilan ro'yxatdan o'tish (`/auth/signup`) barmoq izisiz "signup
  trial" do'koni yaratadi (Telegram xabarsiz, faqat log).
- **Pullik litsenziya** (`License`): `key` (XXXX-... formatda), `customer` (erkin matn), `duration_days`, `max_devices`,
  `status` (`active` | `revoked`), `valid_until` (birinchi aktivatsiyada boshlanadi), `activations[]` (device_id, barmoq izi, IP,
  vaqtlar), `profile` (fiskal sozlama + markirovka majburiyligi, imzolangan token ichida keladi).
- **Token**: Ed25519 imzoli (`LICENSE_SIGNING_KEY`), POS oflayn tekshiradi. `RefreshWindow = 7 kun`, `GracePeriod = 7 kun`
  (oflayn ishlash chegarasi). Do'kon identifikatori: litsenziya uchun `lic-<HMAC(key)>` (kalit oshkor bo'lmaydi), sinov uchun
  `trial-<id>`.
- `LICENSE_ENFORCE_SYNC=true` bo'lsa bulut sinxroni litsenziya tokenini ham talab qiladi; `ShopHardRevoked` har bir
  autentifikatsiyalangan so'rovda bekor qilingan/bloklangan do'konni to'xtatadi.
- `ShopInfo(shopID)` veb-kabinet uchun holatni beradi: `trial | active | expired | revoked | unknown`, tugash sanasi, qolgan kunlar.

### 1.2 Hozirgi admin API [KOD]

`backend/internal/handlers/sync.go` (176-181 qatorlar):

| Endpoint | Vazifa |
|---|---|
| `POST /api/v1/admin/licenses` | litsenziya yaratish (customer, days, max_devices) |
| `GET /api/v1/admin/licenses` | hamma litsenziyalar ro'yxati |
| `POST /api/v1/admin/licenses/{key}/revoke` | bekor qilish |
| `POST /api/v1/admin/licenses/{key}/extend` | kun qo'shish (bekor qilingan qayta tirilmaydi) |
| `POST /api/v1/admin/licenses/{key}/profile` | fiskal/markirovka profili |
| `POST /api/v1/admin/licenses/{key}/release` | qurilma o'rinlarini bo'shatish (kompyuter almashdi) |

Himoya: bitta umumiy `LICENSE_ADMIN_TOKEN` (kamida 32 belgi, aks holda admin API o'chiq), har bir mijoz manzilidan 15 daqiqada 10
ta xato urinish chegarasi, `subtle.ConstantTimeCompare`. `licensetool` faqat kalit juftligini yaratadi (`genkey`).

**Yo'q narsalar:** admin foydalanuvchilar va rollar (RBAC), 2FA, IP ruxsat ro'yxati, admin harakatlari jurnali (audit log), sinovlar
ro'yxati (faqat litsenziyalar ro'yxati bor), mijoz kartasi (telefon, STIR, manzil, kontakt), to'lovlar, hisob-fakturalar, tariflar,
admin UI (faqat curl). `customer` erkin matn bo'lgani uchun litsenziyani akkaunt yoki do'konga bog'lash qiyin.

### 1.3 Akkauntlar, do'konlar, sessiyalar [KOD]

- `accounts` (telefon + parol xeshi) va `account_shops` (bir akkaunt ko'p do'kon) - migratsiya 005.
- `device_sessions` (migratsiya 008): har bir qurilma tokeni bekor qilinadigan sessiya; `kind` (`pos|phone|unknown`),
  `last_seen`, `last_ip`, `created_via` (`login|signup|claim|qr|legacy`).
- `devices` (migratsiya 003): `shop_id, device_id, kassa_no, app_version, first_seen, last_seen`.
- Qurilmani bog'lash kodlari (`signup_link.go`) **xotirada** saqlanadi (bitta server nusxasi uchun to'g'ri, ko'p nusxada emas).

### 1.4 Heartbeat (migratsiya 017) [KOD]

- Desktop har **5 daqiqada** `POST /api/v1/heartbeat` yuboradi (`desktop/src/sync/presence.rs`): `version` (masalan
  `v1.1.0 (abc1234)`), `pending` va `failed` (outbox), `last_backup_at`, `quick_check_ok` (SQLite tekshiruvi), `kassa_no`.
- Server `device_heartbeats (shop_id, device_id)` qatorini yangilaydi, `last_seen` server vaqti.
- `HEARTBEAT_ALERTS=true` (standart o'chiq): faqat **standart do'kon** egasining Telegramiga: ish vaqtida (08-22 Toshkent) 30
  daqiqadan ko'p jim kassa (soatiga bir marta), `failed > 0`, `quick_check` xato. **24 soatdan keyin kassa "o'chirilgan" deb
  hisoblanib xabar berish to'xtaydi** - bu do'kon egasi uchun to'g'ri, lekin vendor uchun aynan teskari: vendorga 24 soatdan ko'p jim
  qurilma eng muhim signal.
- Heartbeatda **yo'q**: printer holati, OS versiyasi, disk bo'sh joyi, DB hajmi, oxirgi muvaffaqiyatli sinxron vaqti, oxirgi xato
  matni, litsenziya turi/tugash sanasi, soat farqi (clock skew). Printer holati toastlari va chop etish jurnali hozir faqat desktopda
  mahalliy (oxirgi commit 3220c22).

### 1.5 Telemetriya va yangilanishlar [KOD]

- `crash_reports` jadvali, `POST /api/v1/telemetry/crash` (bitta yoki paket, qurilma boshiga soatlik chegara, 1 MB),
  `GET /api/v1/telemetry/crashes` - **do'kon tokeni bilan**, ya'ni do'kon o'zinikini ko'radi; vendor uchun hamma do'konlar kesimi yo'q.
- Yangilanish: `GET /api/v1/updates/latest` bitta `UPDATES_DIR/latest.json` yoki `POS_LATEST_VERSION`/`POS_UPDATE_*` env
  qiymatlarini beradi; yo'q bo'lsa 204 va POS GitHub Releases ga o'tadi. **Kanal, foiz bo'yicha bosqichli tarqatish, do'konga
  qarab tanlash, to'xtatish (halt) yo'q** - hamma birdan oladi.
- `docs/RELEASING.md`: SHA-256 tekshiruvi bor; Ed25519 imzo kodi tayyor, lekin `UPDATE_PUBKEY = ""`
  (`desktop/src/updater.rs:17`), ya'ni imzo hali **o'chiq**. Mijozda avtomatik orqaga qaytish bor: yangi versiya 3 daqiqadan kam
  oraliqda 4 marta qayta ishga tushsa, oldingi exe tiklanadi. Ochiq chek yoki to'lov paytida yangilanmaydi.
- GitHub Releases zaxira yo'li bosqichli tarqatishni chetlab o'tadi (har qanday till uni oladi) - rollout boshqaruvi uchun buni
  hisobga olish kerak.

### 1.6 Tarif ilgaklari (entitlements) [KOD]

`backend/internal/entitlements/entitlements.go`: hozir har bir do'konga env standarti (`AI_FREE_MONTHLY_LIMIT`,
`AI_TEXT_MONTHLY_LIMIT`), lekin `SetAIScansResolver` va `SetFeatureResolver` orqali do'konga xos tarif ulash uchun joy tayyor
(`analytics_basic`, `analytics_ai`, `assistant`). Bu tariflar (plans) uchun yaxshi tayanch.

### 1.7 Hujjatlar [KOD]

- `docs/ops/README.md`: kunlik per-shop eksport (`TENANT_BACKUP_*`), tashqi zaxira skripti, `HEARTBEAT_ALERTS`, `DAILY_DIGEST`.
- `docs/legal/uz-legal-research-2026-12.md`: shaxsiy ma'lumotlar (Frankfurt hosting qonuniy, 27-1 modda 2026-03 tahriri),
  elektron tijorat qonuni (oferta talablari, B2B uchun e-hisob-faktura va virtual kassa, alohida bank hisobi), **jismoniy shaxs
  sifatida pul olish mumkin emas** (YaTT/MChJ kerak), avtomatik uzaytirishdan hozircha qochish tavsiyasi.
- `docs/legal/shartlar-draft.md`: oferta qoralamasi, `{{OPERATOR_NAME}}`, `{{INN}}`, to'lov va qaytarish bandlari bo'sh.
- Fiskal tadqiqot (2026-12-08, xotira yozuvi): 943-son qaror bo'yicha savdo hisobi dasturi Davlat reyestriga kiritilishi talabi
  bo'yicha rasmiy javob kutilmoqda.

### 1.8 Xulosa: bo'shliqlar

1. Mijoz (tashkilot) tushunchasi yo'q: litsenziya, sinov, akkaunt, do'kon, qurilma alohida orollar.
2. Litsenziya reyestri JSON faylda, qolgani PostgreSQL da: birlashtirib so'rov qilib bo'lmaydi (masalan "litsenziyasi 7 kunda
   tugaydigan va 2 kundan beri jim do'konlar").
3. Vendor darajasidagi monitoring yo'q (heartbeat alerti faqat bitta do'kon egasi uchun va 24 soatda to'xtaydi).
4. To'lov, hisob-faktura, tarif yo'q; uzaytirish qo'lda `extend` bilan.
5. Bitta umumiy admin token, audit yo'q, 2FA yo'q.
6. Yangilanishlar hammaga birdan, imzo o'chiq.

---

## 2. Dunyo tajribasi: nimani olish kerak

### 2.1 Obuna billing tushunchalari (Stripe, Chargebee, Paddle)

- **Mahsulot / narx / obuna / hisob-faktura** ajratilgan: obuna mijozni, mahsulotni va narxni bog'laydi; har davr uchun hisob-faktura
  yaratiladi va to'lov urinishi bo'ladi [T] https://docs.stripe.com/billing/subscriptions/overview
- **Obuna holatlari** (Stripe): `trialing`, `active`, `incomplete`, `incomplete_expired`, `past_due`, `canceled`, `unpaid`, `paused`.
  To'lov muvaffaqiyatsiz bo'lsa `past_due`; qayta urinishlar tugagach sozlamaga ko'ra `canceled`, `unpaid` yoki `past_due` qoladi.
  `unpaid` da kirishni yopish tavsiya qilinadi. Sinov to'lov usulisiz tugasa `paused` [T] (yuqoridagi URL).
- **Dunning / qayta urinish**: Stripe yangi akkauntlarda standart "2 hafta ichida 8 tagacha urinish"; maxsus jadvalda 3 tagacha
  urinish, har biri oldingisidan N kun keyin. "Qattiq rad etish" (yo'qolgan/o'g'irlangan karta va h.k.) da yangi karta kelmaguncha
  urinilmaydi [T] https://docs.stripe.com/billing/revenue-recovery/smart-retries
- **Proratsiya**: tarif o'rtada o'zgarsa ishlatilmagan vaqt uchun kredit, yangi tarif qolgan vaqti uchun debet; `proration_behavior`
  = `create_prorations` | `always_invoice` | `none` [T] https://docs.stripe.com/billing/subscriptions/prorations
  **Bizga tavsiya**: proratsiyani qilmaslik. Oldindan to'lanadigan davrlar (1/3/6/12 oy); tarifni keyingi davrdan almashtirish yoki
  qolgan kunlarni yangi tarif narxiga qarab kunlarga aylantirish (oddiy, tushunarli) [N].
- **Merchant of Record** (Paddle, Lemon Squeezy, Polar): ular soliq va to'lovni o'z zimmasiga oladi. Paddle O'zbekistonni
  **xaridor mamlakati** sifatida ro'yxatda ko'rsatadi [Q] https://developer.paddle.com/concepts/sell/supported-countries-locales ;
  lekin bizning mijozlarimiz asosan Uzcard/Humo kartali kichik do'konlar, xalqaro MoR ular uchun to'lov usuli bermaydi va O'zbekiston
  ichidagi e-hisob-faktura talabini yopmaydi [N]. **Xulosa: mahalliy provayderlar kerak.**

### 2.2 Qurilmalar parki (fleet) va relizlar

- **Sentry release health**: sessiya, crash-free sessions/users, adoption (oxirgi 24 soatdagi ulush), sessiya holatlari
  `healthy / errored / crashed / abnormal` [T] https://docs.sentry.io/product/releases/health/ .
  Bizda: har bir versiya uchun "ishga tushishlar", "crash bilan tugaganlar" (crash_reports), "avtomatik rollback bo'lganlar"
  (update_marker) va adoption (heartbeat `version`) dan xuddi shunday ko'rsatkich chiqarish mumkin.
- **Google Play staged rollout**: foiz qo'lda oshiriladi, foydalanuvchilar tasodifiy tanlanadi; **halt** qilinsa yangi hech kim
  olmaydi, olganlar shu versiyada qoladi; tuzatish uchun yangi reliz chiqarish tavsiya qilinadi; resume o'sha guruh bilan davom etadi
  [T] https://support.google.com/googleplay/android-developer/answer/6346149
- **MDM uslubidagi heartbeat** (umumiy amaliyot) [N]: qurilma inventari (model, OS, versiya), oxirgi ko'rilgan vaqt, muvofiqlik
  holati (compliance), masofaviy buyruqlar navbati (qurilma keyingi check-in da oladi). Bizning 5 daqiqalik heartbeat aynan shu
  check-in rolini o'ynay oladi: javobga "buyruqlar" (diagnostika yuborish, litsenziyani yangilash, log darajasi) qo'shish mumkin.

### 2.3 Customer success ko'rsatkichlari

- **MRR harakatlari** (ChartMogul/Baremetrics uslubi) [N, standart ta'riflar]: new (yangi), expansion (tarif oshdi), contraction
  (tushdi), churn (ketdi), reactivation (qaytdi). Yillik to'lov MRR ga 12 ga bo'lib qo'shiladi.
- **Churn**: logo churn (do'konlar soni bo'yicha) va revenue churn (pul bo'yicha). Involuntary churn (karta/to'lov muammosi) va
  voluntary churn (o'zi ketdi) alohida sanaladi - dunning birinchisini kamaytiradi.
- **Activation** (bizga moslab) [N]: sinov boshlangandan 7 kun ichida (a) 20+ mahsulot, (b) 1 ta yopilgan smena (Z-hisobot),
  (c) 50+ chek. Activation sinovdan pullikka o'tishning eng kuchli bashoratchisi bo'lishi kutiladi.
- **Health score** (0-100) [N]: masalan 30% foydalanish (oxirgi 7 kun chek soni o'tgan 4 hafta o'rtachasiga nisbati), 20% texnik
  sog'lik (jim emas, failed = 0, quick_check OK, zaxira yangi), 20% to'lov (o'z vaqtida, past_due yo'q), 15% kenglik (nechta kassa,
  telefon ilovasi ulanganmi), 15% support (ochiq murojaat yo'q). Yashil >= 70, sariq 40-69, qizil < 40.

### 2.4 Support vositalari

- **Impersonation** (WorkOS misoli): standart o'chiq, faqat admin yoqadi; boshlashdan oldin **sabab** kiritish majburiy, sabab
  hodisaga yoziladi; sessiya **60 daqiqada** tugaydi; sahifada aniq ramka/banner; tokenda `act` (kim nomidan) claim [T]
  https://workos.com/docs/user-management/impersonation .
  Bizga: vendor admin do'kon **veb-kabinetini faqat o'qish rejimida** ko'radi (yozish yo'q), sabab + muddat + audit; do'kon egasiga
  "Support xodimi sizning kabinetingizni ko'rdi" xabari (Telegram/kabinet) [N, tavsiya].
- **Diagnostika paketi** [N, tavsiya]: POS tugma yoki masofaviy buyruq bilan zip: versiya, OS, printer ro'yxati va oxirgi chop
  etish jurnali, outbox holati (faqat sanoqlar), `PRAGMA quick_check`, oxirgi 500 qator log, sozlamalar (sirlar olib tashlangan).
  **Hech qachon**: mijozlar ro'yxati, telefonlar, cheklar tarkibi, tokenlar, parollar.

### 2.5 Audit, RBAC, xavfsizlik

- **OWASP Logging Cheat Sheet**: admin harakatlari, autentifikatsiya muvaffaqiyat/xatolari, ruxsat xatolari, eksport/import,
  konfiguratsiya o'zgarishlari loglanadi; har yozuvda qachon/qayerda/kim/nima; parol, token, sessiya ID, karta ma'lumoti
  loglanmaydi; loglar o'zgartirishdan himoyalanadi, kirish nazorat qilinadi, saqlash muddati belgilanadi [T]
  https://cheatsheetseries.owasp.org/cheatsheets/Logging_Cheat_Sheet.html
- **Admin RBAC** [N, tavsiya]: `owner` (hammasi, admin qo'shish, kalitlar), `support` (o'qish, diagnostika so'rash, impersonation
  o'qish rejimida, eslatma), `sales` (lead, sinov uzaytirish 7 kungacha, hisob-faktura yaratish), `finance` (to'lovlarni tasdiqlash,
  qaytarish), `release` (rollout boshqaruvi). Xavfli harakatlar (revoke, refund, 100% rollout, kalit almashtirish) uchun qayta
  2FA so'rash.
- **2FA**: TOTP (Google Authenticator) minimal, WebAuthn/passkey yaxshiroq (phishingga chidamli) [N; NIST SP 800-63B umumiy
  tavsiyasi, sahifa o'qilmadi: https://pages.nist.gov/800-63-4/sp800-63b.html].
- **IP allowlist** [N]: admin panel alohida subdomen (`admin.baribiz.uz`), Cloudflare Access yoki server darajasida IP ro'yxati +
  2FA. Admin API umumiy `/api/v1/` dan ajratilgan, cookie `SameSite=Strict`, qisqa sessiya (8 soat), CSRF himoyasi.

---

## 3. Tavsiya: admin panel tuzilishi (IA)

Alohida Vue 3 ilova (`admin/` papkasi hozir bo'sh joy - aynan shu uchun), yoki `web/` ichida alohida yo'l. Til: o'zbek (lotin).

1. **Bosh sahifa (Bugun)**: ochiq alertlar (qizil/sariq), bugun tugaydigan sinovlar va litsenziyalar, past_due to'lovlar,
   jim qurilmalar soni, MRR, faol do'konlar, oxirgi 24 soatdagi crash soni, joriy rollout holati.
2. **Mijozlar**: jadval (nomi, hudud, bosqich, tarif, MRR, health, oxirgi faollik, mas'ul xodim) + filtrlar (bosqich, qizil health,
   7 kunda tugaydi, jim). Mijoz kartasi tablari:
   - Umumiy (kontaktlar, STIR, manzil, manba, eslatmalar, vaqt chizig'i: barcha hodisalar)
   - Do'konlar va qurilmalar (har bir kassa: versiya, oxirgi ko'rilgan, pending/failed, printer, zaxira)
   - Obuna va litsenziya (tarif, davr, keyingi to'lov, qurilma o'rinlari, uzaytirish, bekor qilish)
   - Hisob-fakturalar va to'lovlar
   - Support (murojaatlar, diagnostika paketlari, impersonation tarixi)
3. **Leadlar / voronka**: lead -> sinov -> aktivatsiya -> pullik (kanban yoki jadval), konversiya foizlari.
4. **Qurilmalar parki**: hamma qurilmalar jadvali, ustunlar va filtrlar (jim > N soat, versiya, failed > 0, printer xato,
   quick_check xato, zaxira eski, litsenziya grace rejimida).
5. **Relizlar**: versiyalar, kanallar (`stable`, `beta`, `pilot`), rollout foizi, halt/resume, adoption va crash-free grafigi,
   rollback soni.
6. **Billing**: tariflar va narxlar, hisob-fakturalar, to'lovlar (provayder bo'yicha), dunning navbati, qaytarishlar, e-faktura holati.
7. **Alertlar**: qoidalar, ochiq/yopiq hodisalar, kimga yuborildi, tasdiqlash (ack).
8. **Hisobotlar**: MRR harakatlari, churn, cohort (oy bo'yicha sinov -> pullik), versiyalar ulushi.
9. **Sozlamalar**: admin foydalanuvchilar, rollar, 2FA, IP ro'yxati, audit log ko'rish, provayder kalitlari (faqat holati, qiymati
   ko'rinmaydi).

---

## 4. Ma'lumotlar modeli (PostgreSQL, yangi migratsiyalar)

Asosiy qaror: **litsenziya reyestrini JSON fayldan PostgreSQL ga ko'chirish** (bir martalik import, JSON faylni bir muddat zaxira
sifatida yozib turish). Imzolash mantig'i va token formati o'zgarmaydi, faqat saqlash qatlami. Barcha pul `BIGINT` (so'm, yoki
tiyin - bitta qaror qabul qiling va hamma joyda shu), ID lar UUID v7.

```text
-- Mijoz (tashkilot) va bog'lanishlar
vendor_customers (id, name, legal_form [yatt|mchj|self_employed|unknown], stir, region, address,
                  contact_name, contact_phone, telegram_username, source [referral|dealer|ads|walk_in|signup],
                  stage [lead|trial|active|past_due|suspended|churned], stage_changed_at,
                  owner_admin_id, health_score, health_updated_at, churn_reason, created_at, updated_at)
customer_shops (customer_id, shop_id, linked_at, PRIMARY KEY (customer_id, shop_id))   -- shop_id = lic-.../trial-...
customer_accounts (customer_id, account_id)                                          -- accounts jadvaliga bog'lash
customer_notes (id, customer_id, admin_id, body, created_at)
customer_events (id, customer_id, shop_id, kind, payload jsonb, actor, created_at)    -- vaqt chizig'i

-- Litsenziya (JSON dan ko'chiriladi)
licenses (key_hash, key_last4, shop_id, customer_id, plan_code, max_devices, status, valid_until, created_at, profile jsonb)
license_activations (license_key_hash, device_id, fingerprint jsonb, ip, activated_at, last_seen)
trials (id, shop_id, fingerprint jsonb, origin [device|signup], ip, started_at, ends_at, blocked, extended_by_admin_id)

-- Tarif va obuna
plans (code, name, max_devices, features jsonb, ai_scans_month, active)
plan_prices (id, plan_code, period_months [1|3|6|12], amount, currency 'UZS', valid_from, valid_to)
subscriptions (id, customer_id, shop_id, plan_code, status [trialing|active|past_due|suspended|canceled],
               current_period_start, current_period_end, cancel_at_period_end, auto_renew bool DEFAULT false,
               grace_until, created_at, updated_at)

-- Hisob-faktura va to'lov
invoices (id, number (ketma-ket), customer_id, subscription_id, status [draft|open|paid|void|uncollectible],
          amount_total, vat_amount, period_start, period_end, due_date, issued_at, paid_at,
          efaktura_status [none|sent|accepted|rejected], efaktura_id, efaktura_operator)
invoice_lines (id, invoice_id, description, quantity, unit_amount, amount)
payments (id, invoice_id, provider [payme|click|uzum|atmos|bank|cash], provider_txn_id UNIQUE, amount, status
          [pending|succeeded|failed|canceled|refunded], raw jsonb, created_at, performed_at, canceled_at)
payment_methods (id, customer_id, provider, token_encrypted, card_mask, card_expiry, recurrent_allowed,
                 verified_at, consent_text_version, consent_at, removed_at)        -- karta raqami HECH QACHON saqlanmaydi
dunning_attempts (id, invoice_id, attempt_no, scheduled_at, executed_at, result, error_code)

-- Parkni kuzatish
device_heartbeats (+ yangi ustunlar): os, printer_status [ok|offline|paper_out|error|none], printer_model,
                  last_print_ok_at, last_sync_ok_at, last_error, db_size_bytes, disk_free_bytes,
                  clock_skew_sec, license_kind, license_valid_until, update_channel
device_events (id, shop_id, device_id, kind [crash|rollback|update_ok|update_failed|license_grace|printer_error],
               payload jsonb, created_at)
diagnostic_bundles (id, shop_id, device_id, requested_by, requested_at, uploaded_at, storage_path, size, sha256, expires_at)
device_commands (id, shop_id, device_id, kind [send_diagnostics|refresh_license|set_channel], payload, status,
                 created_by, created_at, delivered_at, done_at)                    -- heartbeat javobida yetkaziladi

-- Relizlar
releases (version, sha256, signature, download_url, changelog, min_supported_from, created_at, published_by)
rollouts (id, version, channel, percent 0..100, status [draft|running|halted|completed|rolled_back],
          started_at, halted_at, halted_reason, created_by)
device_update_state (shop_id, device_id, current_version, offered_version, installed_at, rolled_back_at)

-- Alertlar
alert_rules (code, severity, enabled, params jsonb)
alert_events (id, rule_code, customer_id, shop_id, device_id, opened_at, last_seen_at, resolved_at,
              acked_by, acked_at, notified_channels text[], dedupe_key UNIQUE WHERE resolved_at IS NULL)

-- Support
support_tickets (id, customer_id, shop_id, channel [phone|telegram|visit], subject, status, assigned_to, created_at, closed_at)
impersonation_sessions (id, admin_id, shop_id, reason, mode 'read_only', started_at, expires_at, ended_at, ip)

-- Admin va audit
admin_users (id, email, name, role, totp_secret_encrypted, webauthn jsonb, disabled_at, created_at)
admin_sessions (id, admin_id, token_hash, ip, user_agent, created_at, expires_at, revoked_at)
admin_audit_log (id BIGSERIAL, at, admin_id, ip, action, target_type, target_id, before jsonb, after jsonb,
                 reason, prev_hash, hash)       -- hash zanjiri: o'zgartirish aniqlanadi; faqat INSERT ruxsati
```

Rollout tanlash qoidasi [N, tavsiya]: `bucket = sha256(device_id || version) mod 100`; `bucket < percent` bo'lsa yangi versiya
taklif qilinadi. Shu sababli foiz oshganda avval olganlar ro'yxatdan chiqmaydi (barqaror). `pilot` kanalidagi do'konlar (vendorning
o'z do'koni, ishonchli 2-3 mijoz) har doim birinchi oladi. GitHub Releases zaxirasini faqat `stable` 100% bo'lganda yoqish (yoki
POS da GitHub ga faqat server 404/ulanmasa o'tish, 204 da emas) - aks holda bosqichli tarqatish ma'nosiz.

---

## 5. Mijoz hayot sikli va litsenziya bilan bog'lanishi

```text
lead --(sinov boshladi)--> trial --(to'ladi)--> active --(davr tugadi, to'lanmadi)--> past_due
  |                          |                    ^                                       |
  |                          +--(15 kun, to'lov yo'q)--> churned(trial_expired)          | grace (masalan 7 kun)
  |                                                 |                                       v
  +--(30 kun javob yo'q)--> lost            (to'ladi)+------------------------------- suspended --(30 kun)--> churned
                                                                                         |
                                                                       (to'ladi) --> active (reactivation)
```

- `past_due` davrida litsenziya tokeni yangilanaveradi (do'kon ishlaydi), kassada va kabinetda "To'lov muddati o'tdi" ogohlantirishi.
- `suspended`: **muhim mahsulot qarori** [N]: POS sotishni to'xtatmasligi kerak (CLAUDE.md: kassa hech qachon "sinmasin";
  savdoni to'xtatish do'kon uchun zarar va yuridik nizo xavfi). Tavsiya: sotish va Z-hisobot ishlaydi, bulut (sinxron, Telegram,
  telefon ilovasi, AI, zaxira) to'xtaydi va doimiy banner. Buni ofertada aniq yozish kerak.
- Hozirgi kod bilan moslik: `ShopInfo` holatlari (`trial|active|expired|revoked`) obuna holatidan hisoblanadi; `valid_until` =
  `current_period_end + grace`. `Extend` o'rniga to'lov muvaffaqiyatli bo'lganda `subscriptions` va `licenses.valid_until`
  bitta tranzaksiyada yangilanadi.

---

## 6. O'zbekistonda billing oqimi

### 6.1 Provayderlar taqqoslash

| Provayder | Bir martalik to'lov (havola/checkout) | Karta tokeni / takroriy | Hujjat holati | Izoh |
|---|---|---|---|---|
| **Payme Business** | Merchant API: Payme bizning endpointni chaqiradi: `CheckPerformTransaction`, `CreateTransaction`, `PerformTransaction`, `CancelTransaction`, `CheckTransaction`, `GetStatement` [T] https://developer.help.paycom.uz/metody-merchant-api/ | **Subscribe API**: `cards.create`, `cards.get_verify_code`, `cards.verify` (SMS), `cards.check`, `cards.remove`, `receipts.create`, `receipts.pay`, `receipts.cancel` va boshq. [T] https://developer.help.paycom.uz/metody-subscribe-api/ ; JSON-RPC, `X-Auth: id` (front) / `id:password` (back), karta ma'lumotini serverda shifrlanmagan saqlash taqiqlangan, saqlangan token bilan to'lashdan oldin PIN so'rash **tavsiya** qilinadi [T] https://developer.help.paycom.uz/protokol-subscribe-api/ . `cards.create` javobida `recurrent` belgisi bor [Q] https://joyida.github.io/payme/api/subscribe-protocol.html | Rasmiy, yaxshi | Ulanish talablari va komissiya topilmadi [N]; faqat yuridik shaxs/YaTT [Q, oldingi tadqiqot `pos-uzbekistan.md`]. Foydalanuvchi ishtirokisiz (MIT) yechish ruxsati aniq yozilmagan [N] |
| **Click** | SHOP API: `Prepare` / `Complete` (Click bizning billingni chaqiradi) [T] https://docs.click.uz/en/?p=161 | Karta tokeni: `/v2/merchant/card_token/request`, `/verify` (SMS), `/payment`, `DELETE .../card_token/{service_id}/{token}`; "vaqtinchalik" token to'lovdan keyin o'chadi [Q: yo'llar SDK ro'yxatidan, docs.click.uz sahifasi qisman] | Rasmiy, qismlarga bo'lingan | Takroriy to'lov qoidalari topilmadi [N] |
| **Uzum Bank** | Uzum Checkout, Dynamic QR, Merchant API webhooklari [Q] https://apis.io/providers/uzum/ ; rasmiy portal developer.uzumbank.uz (o'qilmadi) | Card binding va recurring Checkout tarkibida deyilgan [Q] | Qisman | Ulanish arizasi + menejer + shartnoma [Q] https://alteg.io/en/support/knowledge-base/179899/ |
| **Paynet** | Merchant API hujjati topilmadi [N] | Topilmadi [N] | Yo'q | Asosan iste'molchi ilovasi; to'g'ridan-to'g'ri so'rash kerak |
| **ATMOS** (agregator) | `merchant/pay/create` -> `pre-apply` -> `apply` | Uzcard/Humo: `bind-card/init` (SMS) -> `bind-card/confirm` -> `card_token`; keyin token bilan SMS siz yechish (`otp=111111` belgisi) [T] https://docs.atmos.uz/en/ | Rasmiy, batafsil | Takroriy yechish hujjatda aniq ko'rsatilgan yagona provayder (topilganlar ichida). Litsenziya va komissiya tekshirilmagan [N] |
| **Bank o'tkazmasi** (MChJ mijozlar) | hisob-faktura + e-faktura | - | - | Yuridik shaxslar uchun eng tabiiy yo'l; avtomatik tasdiqlash yo'q (bank ko'chirmasidan qo'lda) |

**Humo/Uzcard qoidalari**: MIT/CIT takroriy to'lovlar ayrim gatewaylarda Humo uchun qo'llab-quvvatlanadi deb yozilgan [Q]
https://developer.131.ru/en/payments/cards-humo ; boshqa gatewayda takroriy to'lovda OTP qadam bor [Q]
https://developer.smart-glocal.com/docs/payments/uzbekistan . Markaziy bank / Humo / Uzcard ning karta-on-file (saqlangan karta)
qoidalari bo'yicha rasmiy hujjat **topilmadi** [N]. Uzcard tokenizatsiya ustida ishlayapti [Q] https://api.uzcard.uz/en/?p=19606 .

### 6.2 Tavsiya etilgan bosqichma-bosqich oqim

**Bosqich 1 (S) - "qo'lda, lekin hisobli"**: avtomatik yechish yo'q, oldindan to'lov.
1. Admin panelda tarif tanlanadi -> `invoices` (open) yaratiladi, raqami ketma-ket.
2. Mijozga to'lov yo'li: (a) Payme/Click to'lov havolasi, `account` = hisob-faktura raqami; (b) MChJ uchun bank rekvizitlari.
3. To'lov kelganda: Payme `PerformTransaction` yoki Click `Complete` webhooki -> `payments` (idempotent: `provider_txn_id
   UNIQUE`) -> invoice `paid` -> `subscriptions.current_period_end` + davr -> `licenses.valid_until` yangilanadi -> POS keyingi
   token yangilashda (7 kun ichida) yoki darhol (heartbeat buyrug'i `refresh_license`) oladi.
4. Bank o'tkazmasi: finance roli "to'landi" deb belgilaydi (audit logga yoziladi).
5. Yuridik shaxsga e-faktura: avval Didox/Faktura.uz kabinetidan qo'lda, `efaktura_id` adminga kiritiladi.
6. Eslatmalar: tugashdan 7, 3, 1 kun oldin SMS/Telegram/kassada banner.

Bu bosqich yuridik maslahatdagi "avtomatik uzaytirishdan hozircha qoching" tavsiyasiga mos (`docs/legal/uz-legal-research-2026-12.md`).

**Bosqich 2 (M) - "saqlangan karta, mijoz roziligi bilan"**:
1. Mijoz kabinetda kartani ulaydi (provayder formasi/iframe; karta raqami bizning serverga **kelmaydi**). Payme Subscribe:
   `cards.create` -> `cards.get_verify_code` -> `cards.verify`; yoki ATMOS `bind-card/init` -> `confirm`.
2. Alohida rozilik checkbox: "Har oy N so'm avtomatik yechilsin", matn versiyasi va vaqt `payment_methods` ga yoziladi;
   bir tugma bilan bekor qilish.
3. Davr tugashidan 3 kun oldin ogohlantirish; tugash kuni `receipts.create` + `receipts.pay` (Payme) yoki token payment.
4. **Dunning** (Stripe dan moslab) [N]: 0, +1, +3, +5 kun urinish (to'rtta), har biridan keyin SMS/Telegram; qattiq rad etishda
   (karta bloklangan/muddati o'tgan) urinishni to'xtatib, yangi karta so'rash. 7 kunlik grace tugasa `suspended`.

**Bosqich 3 (L)**: e-faktura operator API (Didox) orqali avtomatik e-hisob-faktura, virtual kassa orqali vendorning o'z
to'lovlarini fiskalizatsiya qilish (elektron tijorat qonuni 23-modda, B2B uchun), dilerlar (hamkorlar) uchun komissiya hisobi.

### 6.3 Soliq va hujjatlar (vendor uchun)

- **Aylanmadan olinadigan soliq**: 2026 yildan YaTT va o'zini o'zi band qilganlar uchun yillik aylanmasi 1 mlrd so'mgacha **1%**
  (O'RQ-1108, 25.12.2025); 1 mlrd dan oshsa QQS va foyda solig'iga o'tish; yuridik shaxsga xizmat ko'rsatilsa ham amal qiladi
  (elektron hujjat tizimi orqali) [Q] https://buxgalter.uz/oz/publish/doc/text212722_sk-2026_yakka_tartibdagi_tadbirkorlar_va_uzini_uzi_band_qilgan_shahslar_uchun_aylanmadan_olinadigan_soliq_buyicha_uzgarishlar ;
  kun.uz 2026 sarhisobida ham 4% dan 1% ga tushirilgani aytilgan [Q] https://kun.uz/news/2026/12/24/soliqdagi-engilliklar-va-biznesning-yangi-boshogriqlari-2026-yil-soliq-sarhisobi-66111 .
  MChJ uchun aylanma soliq stavkasi tekshirilmadi [N].
- **QQS chegarasi**: 1 mlrd dan ~5 mlrd so'mga (12 000 BHM; daryo.uz 5,28 mlrd deb yozgan) oshirildi / oshirilmoqda, 6% soddalashtirilgan
  QQS ayrim savdo/xizmat turlari uchun [Q, yangiliklar, qonun matni o'qilmadi; daryo.uz sahifasi 403 berdi]
  https://kun.uz/news/2026/05/26/kichik-biznes-uchun-qqsga-otish-chegarasi-oshiriladi . Kuchga kirish sanasi va SaaS ga
  qo'llanishi **tekshirilsin**.
- **E-hisob-faktura**: SoliqOnline (my.soliq.uz) yoki ~15 ta vakolatli operator (Didox, Faktura.uz va boshq.), 2026 dan xavf darajasi
  (qizil/yashil) tizimi [Q] https://www.vatupdate.com/?p=355197 , https://gov.uz/oz/advice/784/document/4496 .
  Elektron tijorat qonuni 23-modda: biznes xaridorlar uchun e-hisob-faktura va onlayn virtual kassa talab qilinadi [T, oldingi
  huquqiy tadqiqot, lex.uz 6213428].
- **Ommaviy oferta**: elektron tijorat qonuni 16-modda: sotuvchi nomi, pochta manzili, e-pochta, telefon, narxlar, to'lov, qaytarish
  tartibi; 21-modda: shartlar davlat tilida; 11-modda: bulut xizmatiga obuna "raqamli mahsulot" [T, oldingi tadqiqot].
  Payme Subscribe karta formasida Payme logotipi, Payme ofertasiga havola va "ma'lumotlaringiz sotuvchiga berilmaydi" yozuvi
  bo'lishi shart [T] https://developer.help.paycom.uz/protokol-subscribe-api/ .
- **POS sotuvchisiga litsenziya kerakmi?** Dasturiy ta'minot ishlab chiqish odatda litsenziyalanadigan faoliyat emas [N].
  Tekshirilishi kerak bo'lgan ikki joy: (1) litsenziyalash nizomi ilovalaridagi faoliyat pasportlari, ayniqsa **kriptografik
  vositalar** (bizda Ed25519 imzo, TLS) - DXX sertifikatlash/litsenziya talabi [N] https://lex.uz/docs/-5870213 ;
  (2) **943-son qaror**: savdo hisobi dasturi soliq tizimlari bilan integratsiya va Davlat reyestriga kiritilishi talabi (fiskal
  tadqiqot, rasmiy javob kutilmoqda) [Q] https://lex.uz/docs/-4603329 . To'lov tashkiloti emasmiz: pulni faqat litsenziyali
  provayderlar qabul qiladi, biz pulni ushlamaymiz.

---

## 7. Monitoring va alertlar: "hech bir mijoz yo'qolmasin"

Server tarafida bitta `RunVendorAlerts` goroutine (har 5 daqiqa), natija `alert_events` ga (dedupe), kanallar: vendor Telegram
guruhi (faqat do'kon nomi va raqamlar, **mijozlarning shaxsiy ma'lumoti emas**), admin panel, ixtiyoriy SMS. Har alert
`opened -> acked -> resolved`; 24 soat ack qilinmagan qizil alert qayta yuboriladi (eskalatsiya).

| Kod | Qoida | Daraja | Harakat |
|---|---|---|---|
| `device_silent_4h` | Kassa ish vaqtida 4 soatdan ko'p heartbeat yubormadi (sinxroni yoqilgan, ilgari faol edi) | sariq | support do'konga qo'ng'iroq qiladi |
| `device_silent_24h` | Kassa > 24 soat jim (hozirgi kod aynan shu yerda to'xtaydi; vendor uchun boshlanadi) | qizil | qo'ng'iroq, sabab yoziladi |
| `shop_silent_72h` | Do'konning **hech bir** qurilmasi 72 soat jim | qizil | churn xavfi: mas'ul xodimga vazifa |
| `device_silent_14d` | 14 kun jim | qizil | "yo'qolgan" ro'yxati, haftalik ko'rib chiqish, churn sababi so'raladi |
| `sync_backlog` | `pending > 500` yoki `pending` 2 soatdan beri kamaymayapti | sariq | diagnostika so'rash |
| `sync_failed` | `failed > 0` | qizil | event mazmunini tekshirish (ma'lumot yo'qolishi xavfi) |
| `db_quick_check_failed` | `quick_check_ok = false` | qizil | darhol aloqa, zaxiradan tiklashga tayyorlanish |
| `backup_stale` | `last_backup_at` > 48 soat | sariq | |
| `printer_error` | printer `offline/paper_out/error` 30 daqiqadan ko'p (yangi heartbeat maydoni) | sariq | |
| `crash_spike` | qurilmada 1 soatda >= 3 crash yoki versiya bo'yicha crash-free < 98% | qizil | rolloutni halt qilish taklifi |
| `update_rollback` | avtomatik rollback hodisasi | qizil | rolloutni avtomatik halt (2+ do'konda bo'lsa) |
| `version_too_old` | qurilma `min_supported` dan eski versiyada > 14 kun | sariq | |
| `clock_skew` | qurilma soati serverdan > 10 daqiqa farq | sariq | smena/chek vaqtlari noto'g'ri bo'lishi mumkin |
| `license_grace` | token oflayn grace rejimida (refresh_by o'tgan) | sariq | internet yo'qmi? qo'ng'iroq |
| `trial_ending` | sinov tugashiga 3 kun / 1 kun | sariq | sotuv xodimi qo'ng'iroq qiladi |
| `trial_not_activated` | sinovga 3 kun bo'ldi, 0 chek yoki 0 mahsulot | sariq | onboarding qo'ng'irog'i |
| `license_expiring` | pullik davr tugashiga 7 / 3 / 1 kun, avtomatik to'lov yo'q | sariq | eslatma + qo'ng'iroq |
| `payment_failed` | avtomatik yechish rad etildi | sariq | dunning boshlandi |
| `past_due_grace_end` | grace tugashiga 1 kun | qizil | shaxsiy qo'ng'iroq |
| `usage_drop` | oxirgi 7 kun chek soni 4 haftalik o'rtachaning < 40% | sariq | churn xavfi |
| `device_limit_hit` | `device_limit` xatosi (kassa qo'shmoqchi) | ko'k (imkoniyat) | tarifni oshirish taklifi |
| `trial_farming` | bir IP dan sinov limiti (hozir bor) | ko'k | |
| `orphan_shop` | `shop_id` hech bir `vendor_customers` ga bog'lanmagan | sariq | **har kuni nol bo'lishi shart** |

Kundalik 09:00 xulosa (vendor Telegram): yangi sinovlar, bugun tugaydiganlar, qizil alertlar, jim do'konlar ro'yxati, kecha
tushgan to'lovlar. Haftalik: MRR harakatlari, churn bo'lganlar va sabablari.

Heartbeatga qo'shilishi kerak bo'lgan maydonlar (desktop o'zgarishi, orqaga mos: eski server ularni e'tiborsiz qoldiradi):
`os`, `printer_status`, `printer_model`, `last_print_ok_at`, `last_sync_ok_at`, `last_error` (qisqa kod, matn emas),
`db_size_bytes`, `disk_free_bytes`, `client_time` (clock skew uchun), `license_kind`, `license_valid_until`, `update_channel`,
`rollback_happened`.

---

## 8. Bosqichli reja

### S (1-2 hafta) - "ko'rish va hech kimni yo'qotmaslik"
1. PostgreSQL migratsiyasi: `vendor_customers`, `customer_shops`, `customer_notes`, `admin_users`, `admin_sessions`,
   `admin_audit_log`, `alert_events`.
2. Litsenziya va sinovlarni JSON dan PostgreSQL ga ko'chirish (yoki hech bo'lmasa o'qish uchun har 5 daqiqada sinxron nusxa).
3. Admin login: email + parol + TOTP 2FA, alohida subdomen, IP ro'yxati; `LICENSE_ADMIN_TOKEN` faqat favqulodda (break-glass) va
   ishlatilganda audit + Telegram.
4. Admin UI: Bosh sahifa, Mijozlar (kartasi bilan), Qurilmalar parki (mavjud `devices`, `device_heartbeats`, `device_sessions`,
   `crash_reports` dan), Sinovlar ro'yxati, litsenziya harakatlari tugmalari (mavjud API ni o'raydi).
5. Vendor alertlari: `device_silent_24h`, `shop_silent_72h`, `sync_failed`, `db_quick_check_failed`, `trial_ending`,
   `license_expiring`, `orphan_shop` + kundalik xulosa.
6. Har bir admin harakati audit logga (kim, qachon, IP, oldin/keyin, sabab).

### M (3-6 hafta) - "pul va relizlar"
1. Tariflar, obunalar, hisob-fakturalar, to'lovlar jadvallari; Payme Merchant API yoki Click SHOP API bilan bir martalik to'lov
   (webhook -> avtomatik uzaytirish), bank o'tkazmasini qo'lda tasdiqlash.
2. Heartbeat kengaytmasi (printer, disk, clock skew, litsenziya, oxirgi xato) + `device_commands` (diagnostika, litsenziyani
   yangilash).
3. Relizlar: `releases`, `rollouts`, kanallar, foiz bo'yicha barqaror tanlash, halt/resume, adoption va crash-free grafigi,
   rollback bo'lsa avtomatik halt. **Avval update imzosini yoqish** (`UPDATE_PUBKEY`, `docs/RELEASING.md`).
4. Health score va voronka hisobotlari; impersonation (faqat o'qish, sabab, 60 daqiqa, banner, audit, do'konga xabar).
5. Diagnostika paketi (shaxsiy ma'lumotsiz), 30 kunlik saqlash.

### L (2-3 oy) - "avtomatlashtirish"
1. Saqlangan karta + roziligi bilan avtomatik yechish (Payme Subscribe yoki ATMOS), dunning, karta yangilash havolasi.
2. Didox (yoki boshqa operator) API orqali avtomatik e-faktura; vendorning o'z to'lovlari uchun virtual kassa.
3. Dilerlar/hamkorlar: o'z mijozlarini ko'radigan cheklangan rol, komissiya hisobi.
4. MRR/churn/cohort hisobotlari, eksport (buxgalter uchun CSV).
5. Audit log hash zanjirini tashqi joyga (masalan kunlik hash ni Telegram kanalga) yozish.

---

## 9. Yuridik va biznes: albatta tekshirilsin (must-verify)

1. **Yuridik shakl**: YaTT, o'zini o'zi band yoki MChJ; dasturiy ta'minot/SaaS xizmatlari uchun qaysi biri ruxsat etilgan va
   yuridik shaxslarga e-faktura bera oladimi. Pul olishdan **oldin** ro'yxatdan o'tish shart.
2. **Soliq**: 1% aylanma soliq (O'RQ-1108) vendorga (YaTT/MChJ) qo'llanishi, MChJ stavkasi, QQS chegarasi (12 000 BHM) kuchga kirish
   sanasi, 6% soddalashtirilgan QQS SaaS ga taalluqliligi, IT Park rezidentligi foydasi (PP-388).
3. **Elektron tijorat qonuni** (ZRU-792, ZRU-1173 tahriri 12.12.2026 dan): oferta tarkibi (16-modda), alohida bank hisobi (23-modda
   4-qism), B2B uchun e-hisob-faktura va virtual kassa (23-modda) - vendorning **o'z** obuna to'lovlari uchun.
4. **Avtomatik uzaytirish / saqlangan karta**: qonunda alohida qoida bormi; Markaziy bank, Humo, Uzcard ning card-on-file va
   takroriy yechish (MIT) qoidalari; har yechishda OTP kerakmi.
5. **Provayder shartnomalari**: Payme, Click, Uzum, ATMOS - MBU litsenziyasi (cbu.uz reyestri), komissiya, pul tushish muddati,
   qaytarish (refund) tartibi, Subscribe/token API ga ruxsat olish shartlari, oferta va saytga talablar.
6. **943-son qaror va Davlat reyestri**: savdo hisobi dasturi (POS) reyestrga kiritilishi shartmi (Soliq qo'mitasidan yozma javob).
7. **Litsenziyalash**: kriptografik vositalar bo'yicha talab (Ed25519 imzo, TLS) POS sotuvchisiga taalluqli emasligini tasdiqlash.
8. **Shaxsiy ma'lumotlar**: vendor CRM ga do'kon egalari telefonlari, STIR, manzili yoziladi - bu bizning (vendor) operator sifatidagi
   ma'lumotimiz; maxfiylik siyosatida aks ettirish; impersonation va diagnostika paketlari do'kon mijozlari ma'lumotiga
   tegmasligi; Telegram alertlarda shaxsiy ma'lumot yo'qligi.
9. **Suspended holatda POS xatti-harakati**: to'lanmaganda sotishni to'xtatmaslik va bulutni o'chirish ofertada aniq yozilishi;
   ma'lumotlarni eksport qilish huquqi (ketgan mijoz o'z ma'lumotini olib ketadi).
10. **Qaytarish siyosati** (16-modda): ishlatilmagan davr uchun pulni qaytarish qoidasi va muddati.

---

## 10. Manbalar

Kod: `backend/internal/license/`, `backend/internal/handlers/{license,heartbeat,telemetry,updates,signup_link,sync}.go`,
`backend/internal/db/migrations/{003,005,008,017}_*.sql`, `backend/internal/entitlements/entitlements.go`,
`backend/internal/config/config.go`, `desktop/src/sync/presence.rs`, `desktop/src/updater.rs`, `docs/RELEASING.md`,
`docs/ops/README.md`, `docs/legal/*`.

Veb:
- Stripe: https://docs.stripe.com/billing/subscriptions/overview , https://docs.stripe.com/billing/revenue-recovery/smart-retries , https://docs.stripe.com/billing/subscriptions/prorations
- Paddle mamlakatlar: https://developer.paddle.com/concepts/sell/supported-countries-locales
- Google Play staged rollout: https://support.google.com/googleplay/android-developer/answer/6346149
- Sentry release health: https://docs.sentry.io/product/releases/health/
- WorkOS impersonation: https://workos.com/docs/user-management/impersonation
- OWASP Logging Cheat Sheet: https://cheatsheetseries.owasp.org/cheatsheets/Logging_Cheat_Sheet.html
- NIST SP 800-63B (o'qilmadi): https://pages.nist.gov/800-63-4/sp800-63b.html
- Payme: https://developer.help.paycom.uz/protokol-subscribe-api/ , https://developer.help.paycom.uz/metody-subscribe-api/ , https://developer.help.paycom.uz/metody-merchant-api/ , https://joyida.github.io/payme/api/subscribe-protocol.html (norasmiy)
- Click: https://docs.click.uz/en/?p=161 , https://awesome.ecosyste.ms/projects/github.com%2Fiota-uz%2Fclick (norasmiy SDK)
- Uzum: https://apis.io/providers/uzum/ , https://alteg.io/en/support/knowledge-base/179899/
- ATMOS: https://docs.atmos.uz/en/
- Humo/Uzcard: https://developer.131.ru/en/payments/cards-humo , https://developer.smart-glocal.com/docs/payments/uzbekistan , https://api.uzcard.uz/en/?p=19606
- Soliq: https://buxgalter.uz/oz/publish/doc/text212722_sk-2026_yakka_tartibdagi_tadbirkorlar_va_uzini_uzi_band_qilgan_shahslar_uchun_aylanmadan_olinadigan_soliq_buyicha_uzgarishlar , https://kun.uz/news/2026/12/24/soliqdagi-engilliklar-va-biznesning-yangi-boshogriqlari-2026-yil-soliq-sarhisobi-66111 , https://kun.uz/news/2026/05/26/kichik-biznes-uchun-qqsga-otish-chegarasi-oshiriladi
- E-faktura: https://www.vatupdate.com/?p=355197 , https://gov.uz/oz/advice/784/document/4496
- Litsenziyalash: https://lex.uz/docs/-5870213 ; 943-son qaror: https://lex.uz/docs/-4603329
- Elektron tijorat qonuni (oldingi tadqiqotda o'qilgan): https://lex.uz/ru/docs/6213428
