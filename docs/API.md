# Bari Biz! server API

Live reference (always matches the deployed binary):

- Interactive docs: `https://pos.baribiz.uz/api/docs` (Redoc)
- Machine-readable spec: `https://pos.baribiz.uz/api/v1/openapi.yaml` (OpenAPI 3.1; import into Postman/Swagger UI)
- Source: `backend/api/openapi.yaml`. A Go test (`internal/handlers/openapi_test.go`) fails when a registered route is
  missing from the spec or the spec lists a route that does not exist, so adding an endpoint requires updating the spec.

Sync semantics (events, stock rules, pull cursor) are described in `SYNC_PROTOCOL.md`.

## Versioning policy

- Every business endpoint lives under `/api/v1/`. `/health`, `/pair` and `/api/docs` are unversioned.
- **Compatible changes stay in v1**: new endpoints, new optional request fields, new response fields, new event types, new error codes.
  Clients MUST ignore unknown response fields, and a client that receives an unknown event type through pull MUST skip it.
  The server REJECTS an unknown event type on push, so a new event type is deployed to the server first and to
  clients afterwards.
- **Breaking changes need `/api/v2/`**: removing or renaming a field, changing a field's meaning or unit, making an
  optional field required, changing auth. A breaking change is never made inside v1.
- When v2 ships, v1 keeps working for at least **12 months** and responses on v1 add `Deprecation: true` and
  `Sunset: <date>` headers. Shops run old POS builds for a long time, so removal is announced in the release notes first.
- Event payload evolution follows the same rule: an old client must keep working against a newer server
  (the server ignores payload keys it does not know; omitted keys keep the stored value).
- Clients send `X-App-Version`; the server records it per device (`GET /api/v1/devices`) so the owner can see which
  kassas still run an old build before a version is retired.

## Heartbeat, kassa number, today report (additive)

All three need a PostgreSQL server (`501` otherwise) and the normal bearer token; clients must ignore `404`/`501`.

- `GET /sync/pull?include_self=1`: also returns the caller's own device events (reinstall restore). Default unchanged.
- `POST /heartbeat` (header `X-Device-ID`) body `{version, pending, failed, last_backup_at, quick_check_ok, kassa_no}` ->
  `{ok, server_time}`. Shown as `heartbeat` on each entry of `GET /devices`. `HEARTBEAT_ALERTS=true` (default off) enables the
  Telegram alert loop (kassa silent > 30 min during 08:00-22:00 Tashkent, `failed > 0`, `quick_check_ok = false`; max once an
  hour per device).
- `POST /devices/kassa-no` body `{preferred?}` -> `{kassa_no, conflict, suggested?}`. Lowest free number for a new device,
  the same number again on repeat calls; a preferred number is recorded even on conflict (`conflict:true`, `suggested` = lowest
  free).
- `GET /reports/today` -> `{date, timezone, sales_total, receipts, refunds, refund_count, net_total, profit,
  cost_missing_lines, cash_total, card_total, nasiya_total, by_kassa:[{kassa_no, receipts, sales_total, refunds, profit,
  cash_total, card_total, nasiya_total}]}` for the Tashkent calendar day. `refunds` is positive; `cash+card+nasiya = net_total`.

## Sessions and tokens

Three kinds of Bearer tokens are accepted on every authenticated endpoint:

| Token | Format | Notes |
| --- | --- | --- |
| Device session | `bd1.<session id>.<secret>` | Minted by `/auth/login`, `/auth/signup`, `/auth/link/claim` and `/auth/qr/approve` (always returned in the existing `sync_token` field). Revocable per device. The server stores only `SHA-256(secret)`. |
| Legacy shop token | `bz1.<b64 shop id>.<hmac>` | Stateless, not revocable per device. Still returned by `/license/trial|activate|refresh`. Accepted while `LEGACY_SHOP_TOKENS` is not `false` (default `true`); each shop that still uses one is logged at most once an hour. Set `LEGACY_SHOP_TOKENS=false` only after every client (and the license endpoints' consumers) moved to sessions. |
| Global `SYNC_TOKEN` | opaque | Shop `default` (owner / Telegram setup). |

- The mint endpoints accept optional `device_id`, `device_name` (max 60 chars, default `Qurilma`) and `kind` (`pos`|`phone`).
  Without `device_id` a random one is generated. For the QR flow the device fields of `/auth/qr/start` are used (the
  session belongs to the REQUESTING device). A new session replaces older active sessions of the same `(shop, device_id)`.
- `GET /sessions` lists the shop's active sessions (`id, device_name, kind, created_at, last_seen, ip_masked, via, current`),
  `DELETE /sessions/{id}` revokes one (also your own), `POST /sessions/revoke-others` revokes all but the caller,
  `POST /auth/logout` revokes the caller (a no-op `200` for legacy tokens).
- A revoked session answers `401 {"error":"session_revoked"}` on every endpoint. A shop whose license was revoked or whose
  trial was blocked answers `403 {"error":"shop_revoked"}` on every endpoint (checked against the registry, cached 30 s;
  expiry and the `X-License-Token` requirement are NOT part of this check: `LICENSE_ENFORCE_SYNC` stays a separate opt-in).
- At most 20 active devices per shop (active sessions plus the device registry); revoking a session frees its slot and slots
  of devices silent for 90 days are reclaimed. `409 too_many_devices` otherwise.
- `last_seen` / `last_ip` (masked) are updated at most once a minute per session. A "new device" signal is written to the
  server log only (never to Telegram, never with secrets).

### QR login confirmation number

`POST /auth/qr/start` returns a 2-digit `match` (10..99) ONLY to the requesting device; it is not part of the QR and not
returned by `/auth/qr/info`. The device displays it and the approving phone must send it as `match` with `approve:true`
(`400 match_failed` otherwise; the third wrong attempt destroys the request). `approve` answers `{ok, store_name}` so the new
device can show "Tasdiqlandi: <store>". Clients MUST verify the host of every `baribiz://` link (`u=` base URL) against the
server they are signed in to before acting on it; the server does not change the link format.

### Limits

Password endpoints reserve an attempt before verifying (5 per phone+client, 30 per phone, 20 per client per 15 min; IPv6
clients count by their /64) and run at most 4 argon2 operations at once (`503 busy`, `Retry-After: 2`). Other limits:
`GET /products` `limit` default 200, max 2000 with keyset paging via `after` / `X-Next-Cursor` (every product carries `unit` = `dona|kg|litr|metr`, plus read-only `expiry_date` / `expiry_days`
of its latest dated delivery, `null` when none, and read-only `variants` = its active size / colour variants, omitted when none, see "Clothing modules" in SYNC_PROTOCOL.md; owner shift views carry `kassa_no` and `cash_diff_reason`; see SYNC_PROTOCOL.md); `POST /sync/push` 120 requests/min per shop (`429 rate_limited`); crash telemetry 30/hour per
device; signup 200/hour globally; admin endpoints 10 failed tokens per 15 min per client and `LICENSE_ADMIN_TOKEN` of at least
32 characters. API responses carry `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer` and
`Cache-Control: no-store`; license keys are redacted from the request log.

### Website API (`/api/v1/web/*`)

Cookie-session API of the baribiz.uz cabinet (tag `Web` in `backend/api/openapi.yaml`). Same origin through the reverse
proxy, so there are no CORS headers on these routes. It is a separate credential from the device tokens above: Bearer
tokens (device, legacy, global, admin) answer 401 `not_logged_in` on `/web/*`, and the cookie is accepted nowhere else.
No web response ever contains a `sync_token` or a sync URL.

- Cookie `bz_web`: 32 random bytes (base64url), only the SHA-256 is stored; `HttpOnly; Secure; SameSite=Lax; Path=/;
  Max-Age=7 days`. It is renewed when the last renewal is more than an hour old and never lives past 30 days from login.
  Missing, expired or revoked: `401 {"error":"not_logged_in"}` and the cookie is cleared. At most 20 active logins per
  account (oldest revoked). Expired sessions are deleted daily.
- CSRF: every POST/DELETE needs `Content-Type: application/json` (else 415) and an `Origin` equal to one of
  `WEB_ALLOWED_ORIGINS` (default `https://baribiz.uz`; `http://localhost:5173` only with `WEB_DEV=1`), else
  `403 {"error":"bad_origin"}`. GETs never change state.
- `POST /auth/register`, `POST /auth/login` reuse the signup / login code: the same limits, throttling buckets (shared with
  `/auth/login`), argon2 slots and dummy hash. `POST /auth/logout` is idempotent. `GET /me` returns the account, its shops,
  per-shop license state (`trial|active|expired|revoked|unknown`, plan, `expires_at`, `days_left`) and device slots
  (`active` of `limit` 20).
- `GET /shops/{shop_id}/sessions` / `DELETE /shops/{shop_id}/sessions/{id}`: device sessions (as `GET /sessions`) plus
  `legacy_devices` (kassas on old shop tokens). A shop not linked to the logged-in account is `404`, never `403`.
- `POST /shops` adds a trial shop: max 3 per account per 24 hours (the registration shop is not counted) and
  `WEB_MAX_SHOPS_PER_ACCOUNT` (default 10) in total.
- `GET /sessions`, `DELETE /sessions/{id}`: the account's website logins (`ip_masked`, `ua_short`, `current`).
- No SMS verification yet: a phone number is not proven at registration (phase 3).

### AI: chekdan kirim

`POST /api/v1/ai/receipt` (shop Bearer, `X-Device-ID` not required) body `{"images":[{"mime":"image/jpeg","data_base64":"..."}]}`,
1..3 photos (JPEG/PNG/WebP, magic bytes checked, each at most `AI_MAX_IMAGE_BYTES`, body at most 20 MiB). Answers a draft
`{doc_type, supplier, date, currency, items[{idx,name,qty,unit,unit_price,total,flags[],matches[]}], discount, total,
checks{sum_ok,line_math_ok,date_ok}, warnings[], usage{scans_used,scans_limit,resets}}`. Validation (line math, sum minus
discount, date plausibility, unit normalization) is done by the server; `matches` are up to 3 products of the caller's shop
(`score` 0..1, 1 = exact barcode); for `is_weighed` products the client converts kg to grams. The AI never changes stock.
`GET /api/v1/ai/usage` returns the `usage` block (+ `configured`). Limits: 6 requests/min per shop (`429 rate_limited`),
`AI_FREE_MONTHLY_LIMIT` scans per calendar month (`429 ai_quota_exceeded` + `usage`); a scan counts only when the provider call
succeeded. Errors: `400 invalid_image|too_many_images|image_too_large`, `501 ai_requires_postgresql`, `502 ai_provider_failed`,
`503 ai_not_configured|ai_busy`, `504 ai_timeout`. Nothing is stored or logged except counters. Config: `AI_PROVIDER`,
`DEEPSEEK_API_KEY`, `AI_MODEL`, `AI_BASE_URL`, `AI_FREE_MONTHLY_LIMIT`, `AI_MAX_IMAGE_BYTES` (see `backend/.env.example`).


### AI yordamchi (owner chat)

`GET /api/v1/ai/assistant/status` -> `{"enabled","daily_limit","used_today"}` (`enabled` = `AI_ASSISTANT_ENABLED=true` and an AI key is configured).
`POST /api/v1/ai/assistant` (shop Bearer) body `{"consent":"ai-v1","messages":[{"role":"user|assistant","content"}] (1..20, each <= 2000 chars, last is user),
"context":{"now","shop_name","today":{sales_total,sales_count,cash,card,debt},"products":[{id,name,barcode,stock_text,sale_price,cost_price,sold_30d,status}] (<= 80)}}`
-> `{"reply","actions":[{"id","tool","args","summary"}],"usage":{"used_today","daily_limit"}}`. Tools: `set_sale_price{product_id,new_price_uzs}`,
`record_intake{product_id,units,unit_cost_uzs,supplier_name?}`, `record_writeoff{product_id,units,reason}`. The server never executes anything: it drops
unknown tools, product ids absent from the context, non-integer or out-of-range values and price changes above 10x, and builds `summary` itself.
Limits: 12 requests/min per shop (`429 rate_limited`), `AI_ASSISTANT_DAILY_LIMIT` (default 60) per shop and day (`429 assistant_daily_limit`; in-memory, Asia/Tashkent day,
only answered requests count). Errors: `503 assistant_disabled|ai_busy`, `403 plan_required`, `400 invalid_request|ai_consent_required|invalid_messages|too_many_messages|message_too_long|invalid_context|too_many_products`,
`502 ai_provider_failed`, `504 ai_timeout`. Nothing is stored; the log has counters only.


### Analytics ("Tahlil")

`GET /api/v1/analytics/products` (paged, `sort|order|status|q|limit|offset|window`), `GET /api/v1/analytics/products/{id}`,
`GET /api/v1/analytics/insights` (`window|limit|type|ai=0|1`), `GET /api/v1/analytics/whatif?product_id=&price=&window=`.
Shop Bearer, PostgreSQL only (`501 analytics_requires_postgresql`), `window` 7..365 days (default 90, the incomplete current
day is not counted), 30 requests/min per shop, results cached 15 minutes per (shop, window). Plan gate
`entitlements.Has(shop, "analytics_basic" | "analytics_ai")`, allowed by default; denied -> `403 {"error":"plan_required","feature":...}`.
Full schemas are in `/api/v1/openapi.yaml` (tag Analytics).

What is computed (code only, deterministic; the AI never computes a number):
- **Velocity** (units/day) over days the product WAS IN STOCK only: the stock timeline is reconstructed backwards from the current
  stock using intakes, sales, write-offs, adjustments and audit corrections. A day with sales always counts as available. Weighed
  products work in grams internally and are displayed in kg.
- **Own cycle** (`own_cycle_days`): median of the last 20 gaps between sale days (stock-out days inside a gap are subtracted),
  blended 70/30 with the median intake interval (capped at 4x the sales gap) when there are at least 3 intake days.
- **Status** relative to the own cycle, `r = days_since_last_sale (minus stock-out days) / own_cycle`: `dead` r > 6 and >= 45 days
  and stock on hand; `stagnant` r > 3 and >= 14 days and cover > max(2 cycles, 21 days); `slow` r > 2, or a significant downtrend
  with r > 1; `fast` significant uptrend (>= +25%, Welch |t| >= 2) with r <= 1; else `normal`. Fewer than 5 sale days or 14
  available days -> `insufficient_data` (no advice), except `dead` after >= 60 days without a sale with stock on hand.
- **Trend** recent third (>= 14 days) vs earlier part, same significance guard. **Weekday index** only with >= 6 weeks of
  available days, >= 15 sale days and >= 4 observations per weekday. **ABC** by profit (A: top 80% cumulative, B: next 15%),
  **XYZ** by the coefficient of variation of availability-scaled weekly demand (X < 0.5, Y < 1.0, else Z; needs >= 6 weeks).
- **Expiry risk** (estimate, no dates are stored): FIFO age of the remaining units from intake dates vs a shelf-life class
  (`fresh_1_3d` 3 d, `fresh_4_7d` 6 d, `chilled_1_4w` 21 d, `ambient_1_6m` 105 d, `long_6m_plus` 365 d, `nonperishable`: none).
  Units at risk = units that, selling at the measured velocity oldest-first, would still be on the shelf when their batch's
  life ends. The class comes from the cached AI classification of the product NAME (`product_class`) or a conservative
  Uzbek/Russian/English keyword table (ambiguous names resolve to the LONGER class; unknown names make no claim).
- **What-if**: log-log elasticity from the product's own price history only with >= 3 price levels (prices within 3% merge) with
  >= 7 selling days each, 95% t-interval, clamped to [-6, 0]; otherwise a wide prior [-2.0, -0.3] (confidence low). Returns ranges
  and the assumptions; refuses on thin data and on price moves over 50%.
- **Promotion candidate**: not fast, cover >= max(30 days, 3 cycles), and (list margin >= 15% or expiry risk high). The discount
  band is capped at 30% and never below cost (+2% margin; exactly cost when expiry risk is high).

AI helpers (only through the gateway; `AI_TEXT_MONTHLY_LIMIT`, default 100 text calls per shop and month, a counter separate
from receipt scans): `ai=1` first classifies up to 120 unclassified product NAMES (batches of 40, names only, cached), then
asks for a short Uzbek summary + action list over the computed insight facts (short refs `p1..`, no product ids). A verifier
rejects the AI text if any number is not in the facts (within rounding) or a ref is unknown; then, and on any AI failure, quota
or plan denial, the template narrative is returned with `narrative.ai_status`. Privacy: no photos, receipts, customers, phones,
suppliers or ids leave the server in these calls.

### Cafe / fast-food mode

- `GET /api/v1/shop/features` -> `{"features": {...}, "updated_at": "..."}`: the shop's feature profile (the desktop
  `CafeFeatures` JSON: `business_type` = `shop|fastfood|cafe`, `menu_grid`, `order_types`, `service_charge_pct`, ...).
  Never set = `{"features": {}, "updated_at": ""}`, which means `business_type: shop`.
- `PUT /api/v1/shop/features`: the body is the feature object itself (JSON object, at most 16 KiB, unknown keys kept,
  `business_type` must be `shop|fastfood|cafe` when present; `400 invalid_features`, `413 features_too_large`). It is applied
  as a `cafe_features` sync event, so kassas and phones receive it through `GET /sync/pull`; last write wins. Same bearer
  auth as the other shop endpoints; `X-Device-ID` optional.
- Products carry `track_stock` (bool, always present in `GET /products` and the `products` snapshot section).
- A cafe sale carries an optional `cafe` object (the order: number, type, service charge, kitchen lines), see SYNC_PROTOCOL.md
  "Cafe / fast-food". The `sales` snapshot section returns it for cafe sales only.
- Telegram: for a shop with cafe orders in the period (or `business_type` other than `shop`), `/bugun` and the Z-report alert
  add `Buyurtmalar: N ta • O'rtacha chek: X so'm`, `Shu yerda: a • Olib ketish: b • Yetkazish: c`, `Xizmat haqi: Y so'm`.
  Refund sales are not counted. Plain shops get exactly the old text.
