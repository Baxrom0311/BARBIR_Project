# Backend audit (Go + PostgreSQL) - BARIBR / Bari Biz!

Scope: `backend/` (cmd/server, internal/handlers, db, license, tenantbackup, ai, telegram, migrations 001..014, docker, CI). Read-only, no builds or tests run.
Files read in full: `cmd/server/main.go`, `config/config.go`, `handlers/{sync,sessions,auth,authguard,license,pairing,qr_login,signup_link,web(1-330),updates,telemetry,ai,assistant,restore,middleware}.go`, `db/{store,sessions,shop,devices}.go`, `license/{shoptoken,store}.go` plus parts of `license/service.go`, `tenantbackup/backup.go`, `db/tenant.go` (ledger), migrations 001/002/003/007, `Dockerfile`, `docker-compose.yml`, `.github/workflows/ci.yml`.
Not read in depth: `analytics/*`, `ai/*` internals, `tenantbackup/import.go`, `db/shifts.go`, `db/local_store.go`, `mockseed`, migrations 004-006/008-014.

## Summary

The tenant boundary is well built. Every query I read filters on `shop_id` taken from the request context, and the context is set only by `requireAuth` from the token. Sync is genuinely idempotent: `sync_events` dedup, then a second business-key `ON CONFLICT` guard, so a replay under a new event id does not double-move stock. Per-event savepoints keep one poison event from blocking the batch. Tokens, rate limits, QR pairing, web sessions and the admin API are carefully done and hard to attack.

The weak spots are not classic vulnerabilities. They are:
- one wrong money number shown to the owner (debt summary),
- state that lives outside Postgres (the license/trial registry file),
- cross-device ordering gaps in the sync projection,
- a latent fallback that hands the global token to a non-default shop,
- no CI coverage of the Postgres paths, which are the ones that matter,
- operations: a single host, manual deploys, backups on the same disk.

No P0 found. I found no path by which shop A can read or write shop B with a valid configuration.

## Findings

| # | Sev | Area | Finding | Fix effort |
|---|-----|------|---------|-----------|
| 1 | P1 | Money | `GetDebtSummary` sums lifetime debt and ignores repayments (dashboard, Telegram `/qarz`, mobile) | S |
| 2 | P1 | Ops/State | License/trial/revocation registry is a JSON file (`licenses.json`), not in Postgres or backups, non-fsynced. Compose deploy puts it on an ephemeral path | M |
| 3 | P1 | Tenant | `pairingToken()` falls back to the global `SYNC_TOKEN` for a non-default shop, and otherwise mints a non-revocable legacy token | S |
| 4 | P1 | Tests | CI has no Postgres service, so every `*_pg_test.go` (sync projection, tenant isolation, shifts, sessions) is skipped | S |
| 5 | P2 | Sync | `product_upsert` has no last-writer-wins guard: a stale offline edit overwrites a newer price/name | S |
| 6 | P2 | Sync | Sale/intake/writeoff/audit for a product the server does not know yet silently drops the stock effect, with no later reconcile | M |
| 7 | P2 | Sync | `handover_accept` arriving before its `shift_close` is lost: shift stays `pending` forever on the server | S |
| 8 | P2 | Perf | Timestamps are TEXT, filtered via a plpgsql `baribiz_safe_ts()` (not indexable): "today", movements, analytics scan every sale of a shop | M |
| 9 | P2 | Migrations | No version table, whole schema re-run on every boot, gap at 006, no cross-instance lock, ACCESS EXCLUSIVE ALTERs on a live table | M |
| 10 | P2 | Auth | Legacy `bz1.*` tokens never expire and cannot be revoked. `bd1.*` sessions never expire. No limiter on failed bearer attempts | M |
| 11 | P2 | Config | Rate limiting depends on `LICENSE_TRUST_PROXY`. Wrong value means one global bucket (login/signup DoS) or spoofable IPs. State is in memory | S |
| 12 | P2 | Cost | Free-trial signup farming multiplies AI quota (10 scans per shop, 200 signups/h server-wide), no global AI budget. AI request concurrency is unbounded (20 MB bodies) | S |
| 13 | P2 | Abuse | Crash telemetry and sync log have no retention. Crash limiter keyed on client-chosen `X-Device-ID`, so it is bypassable | S |
| 14 | P2 | Supply chain | OTA `.exe` is trusted on the server's word: SHA-256 in the manifest from the same server, no signature. Any shop token (including free trial) can download | M |
| 15 | P2 | Ops | Backups: per-tenant NDJSON on the same disk as Postgres, encryption optional, no `pg_dump`/WAL in repo, `baribiz-backup.sh` not versioned, no restore rehearsal in CI | M |
| 16 | P2 | Ops | Single process holds in-memory state (QR/link codes, limiters, assistant daily counter, analytics cache): not horizontally scalable, restarts reset limits | L (only if scaling) |
| 17 | P2 | Product | Telegram bot, crash alerts and shift alerts serve only `default` shop. Every other shop gets nothing | M |
| 18 | P3 | Shutdown | 5 s shutdown vs 80 s AI requests. `log.Fatalf` in goroutine skips defers. `WriteTimeout` 15 s can cut a 4 MB pull on slow mobile links | S |
| 19 | P3 | Container | Dockerfile: root in scratch, Go 1.22 (EOL), x/crypto 0.31. Compose publishes 8080 on all interfaces and sets no license/AI/backup env or volume | S |
| 20 | P3 | Auth | Phone-number squatting: `/auth/register` creates an account for any phone with no verification. `isMobileDevice` prefix `mob-` skips device binding (only when `LICENSE_ENFORCE_SYNC=true`, default off) | S |

## Details

### 1. Debt summary ignores repayments (P1)
`internal/db/store.go:886-894`:
```
SELECT COALESCE(SUM(debt_uzs),0) FROM stock_intakes WHERE shop_id=$1
SELECT COALESCE(SUM(debt_uzs),0) FROM sales WHERE shop_id=$1 AND debt_uzs>0 AND is_refund=FALSE
```
Scenario: a customer buys 500 000 on credit and pays it back through a `customer_debt_tx` payment. `sales.debt_uzs` stays 500 000 forever, so `/api/v1/dashboard/debts` (used by mobile) and Telegram `/qarz` (`telegram/bot.go:196`) show the debt as owed. The true balance already exists server-side: `customers.balance_uzs` and `suppliers.balance_uzs`, projected by `projectLedger` (`db/tenant.go`) as a commutative sum. The same applies to supplier debt: a supplier payment does not reduce `stock_intakes.debt_uzs`.
Fix: `SUM(balance_uzs) FILTER (WHERE balance_uzs > 0)` from `customers` / `suppliers` (S). Check what the desktop screen shows and align it to the same definition.

### 2. License registry is a file outside Postgres (P1)
`license/store.go:44-59`: `json.MarshalIndent`, `WriteFile(tmp)`, `Rename`. There is no `fsync` of the temp file or the directory, so a power cut can leave an empty or old file, and an empty file is then read as "corrupt, refuse to start" (good) or, if the rename was lost, as "old state" (revoked licenses come back, trial history is lost).
This file holds licenses, trials, blocks and revocations. `CheckShop` and `ShopHardRevoked` read it on every authenticated request (30 s cache). It is not covered by `tenantbackup` (that exports per-shop tables only) and not by Postgres backups. `config.go:75` defaults the path to `./licenses.json` when `LOCALAPPDATA` is unset, i.e. the working directory of the container (`/` in the scratch image) when run via `docker-compose.yml`, which mounts no volume for it. A container recreate would reset every trial (farming) and drop every paid license. The live systemd deploy probably sets `LICENSE_STORE_PATH`, but nothing in the repo enforces it.
Fix: (a) short term: `f.Sync()` before rename plus fsync the dir, document and require `LICENSE_STORE_PATH`, add the file to `baribiz-backup.sh`; (b) proper: move licenses/trials/devices into Postgres tables (M).

### 3. Pairing hands out the global token / a non-revocable token (P1)
`handlers/pairing.go:84-92`:
```go
func (a *API) pairingToken(shop string) string {
    if shop != "" && shop != db.DefaultShop {
        if tok := a.License.MintSyncToken(shop); tok != "" { return tok }
    }
    return a.SyncToken          // global default-shop token
}
```
Two problems.
(a) If `License` is nil or has no signer (misconfig, `LICENSE_SIGNING_KEY` removed, or the licensing block failing at boot), `MintSyncToken` returns "". A caller authenticated with a still-valid `bd1.*` session of shop X then receives the owner's global `SYNC_TOKEN` from `GET /api/v1/pairing` and becomes `default` shop. `resolveToken` accepts `bd1.*` without a License. This is a cross-tenant escalation that needs a config mistake to trigger, but the fallback should never exist.
(b) Even in the normal case a session-authenticated phone/POS gets a stateless `bz1.*` token: never expires, not tied to a device, not listed in `/sessions`, and not revocable. It also bypasses the intent of `LEGACY_SHOP_TOKENS=false`: the QR then carries a token that `resolveToken` rejects (`!a.DisableLegacyShopTokens`).
Fix: for non-default shops mint a `bd1` session via `mintToken` with a device name from the phone, return 503 if impossible, never return `a.SyncToken` to a non-default shop (S).

### 4. CI does not run the Postgres tests (P1)
`.github/workflows/ci.yml:23` runs `go test ./...` with no Postgres service. Every `*_pg_test.go` starts with `t.Skip("BARIBR_TEST_DATABASE_URL not set")` (`store_pg_test.go:20,73,230`, `accounts_pg_test.go`, plus sessions, shifts, tenant, web sessions, handlers `*_pg_test.go`). `ProcessSyncBatch`, stock rules, ledger projection, tenant isolation and shift handover are exactly the code that must not regress, and none of it executes in CI. The owner's Mac does not build, so CI is the only gate.
Fix: add `services: postgres:16` and `BARIBR_TEST_DATABASE_URL` to the backend job (S). Also add `-race` and `govulncheck`.

### 5. Product upsert is not last-writer-wins (P2)
`store.go:370-396`: `ON CONFLICT (shop_id,id) DO UPDATE SET name=..., sale_price=..., ... updated_at=EXCLUDED.updated_at` has no `WHERE EXCLUDED.updated_at >= products.updated_at` (compare `staff_upsert` at 564, which has it). Scenario: kassa 2 is offline for two hours having edited price to 8 000 at 10:00. Kassa 1 sets 9 000 at 11:00 and syncs. Kassa 2 reconnects and pushes its 10:00 event: the server price goes back to 8 000, and the event is logged to `sync_log`, so other kassas pull it too.
Fix: add the same guarded `WHERE` using `baribiz_safe_ts` and skip the sync_log append when the update lost (S).

### 6. Stock effect dropped for not-yet-known products (P2)
`store.go:449-455` (sale), `499-516` (intake), `645-656` (writeoff), `695-709` (audit): `if pid == "" { continue }` / `if pid != ""`. The event is accepted and marked synced. When the matching `product_upsert` arrives later (mobile creates the product, the kassa sells it first; or events from two devices interleave), the product is created with `stock_qty = 0` (the payload stock is intentionally ignored). The earlier sale/intake movement is never re-applied, so server stock differs from the kassas permanently. `stock_adjust` at least logs it (`:728`); the others are silent.
Fix: record the unresolved movement (a small `pending_stock_moves(shop, barcode/product_id, delta)` table) and apply it in the `product_upsert` branch, or reject with a retryable status so the device re-sends later (M).

### 7. Handover accept before close is lost (P2)
`store.go:598-620` + `acceptHandover` (`:1202`): `UPDATE ... WHERE status='closed' AND handover_status='pending'`. If the accepting kassa pushes before the closing kassa's `shift_close` (different devices, offline), the UPDATE touches 0 rows, `known=false`, the event is only relayed. The later `shift_close` inserts `handover_status = 'pending'` from its payload, and nothing applies the accept again. The shift then shows as awaiting handover on the server/mobile while the money was already taken.
Fix: store accepts in a side table and merge in `writeShift`, or make the closing UPSERT take the accept if present (S).

### 8. TEXT timestamps and plpgsql parse in every filter (P2)
`sales.created_at`, `stock_intakes.created_at`, etc. are `TEXT` (001_init.sql:27,73,117...). All date logic goes through `baribiz_safe_ts(created_at)` (plpgsql with an exception block, `STABLE`, not indexable), e.g. `GetTodaySummary` (`store.go:802`), `ListMovements` (ORDER BY on it). Postgres can only use the `(shop_id, ...)` prefix, so each dashboard/Telegram call evaluates the function for every sale of the shop. At 3 kassas x ~300 sales/day x 1 year = roughly 300k rows per shop, each call parses 300k texts through exception-handling PL code. Also mixed formats (RFC3339 with offset vs without) sort wrongly as text in the `ORDER BY created_at DESC` indexes.
Fix: add a real `created_ts timestamptz` column filled at insert (from `baribiz_safe_ts`), backfill, index `(shop_id, created_ts)`, switch queries (M).

### 9. Migration mechanism (P2)
`store.go:110-161`: all `.sql` files are `Exec`'d on every start; no `schema_migrations`, no checksums, no advisory lock. Number 006 is missing (cosmetic but confusing). 002 contains `ALTER TABLE ... ADD CONSTRAINT PRIMARY KEY` guarded by `pg_constraint` (fine), but 012/014-style `ALTER TABLE ... ADD COLUMN` on a big `sales` table takes ACCESS EXCLUSIVE on every boot check until the statement completes (cheap when the column exists, but still a lock request that queues behind a long reader and blocks all writers while it waits). Two instances starting together (deploy overlap) can deadlock on the same DDL. `backfillTenantState` is guarded by a flag, good.
Fix: `schema_migrations(version, checksum)` + `pg_advisory_lock` around the loop, `SET lock_timeout` per DDL (M).

### 10. Token lifecycle (P2)
- `bz1.*` (`license/shoptoken.go`): HMAC of the shop id only. No issued-at, no expiry, no per-device id, revoked only when the whole shop is blocked. A leaked token (phone photo of a QR from `/pair`) is valid forever. Key is derived from the license-signing seed, so rotating the seed to invalidate tokens also invalidates every license token.
- `bd1.*` sessions: no `expires_at`, no idle expiry (`last_seen` is only for display). `device_sessions` rows are never purged. Token is not bound to `X-Device-ID` (`resolveToken` ignores it), so a stolen token can push under another device id.
- Failed bearer auth has no limiter. `SYNC_TOKEN` minimum is 16 chars (`config.go:127`); a short owner-chosen value is online-guessable at network speed. `bd1` is 256-bit so only SYNC_TOKEN matters.
Fix: idle expiry (e.g. 90 days) on sessions plus purge job, per-IP failed-bearer limiter, require >= 32 chars for SYNC_TOKEN, plan `bz1` removal (`LEGACY_SHOP_TOKENS=false` once clients are migrated) (M).

### 11. Client-IP dependency (P2)
`license.go:70-86`: with `LICENSE_TRUST_PROXY=false` behind nginx every client has the proxy's IP, so `authMaxPerIP=20` per 15 min, signup 5/h, QR start 10/min, claim 10/min become one global bucket: any single user (or attacker) locks everyone out of login and signup. With `true`, `/pair` loopback gate is intentionally disabled (OK), and it requires exactly one proxy. All limiters are in-memory (reset on every deploy restart, which also resets brute-force counters).
Fix: log a startup warning when listening on loopback/behind proxy with trust off; startup self-check that `X-Forwarded-For` is honored; move the auth counters to Postgres if scaling (S).

### 12. AI cost control (P2)
Quota is per shop (`AIFreeMonthlyLimit`=10 scans, 100 text calls), but shops are free to create (5/IP/h, 200/h global, no phone verification, a phone number can be anything). One actor can mint hundreds of trial shops per day and get 10 scans each; no global monthly spend cap or kill switch on provider cost. `handleAIReceipt` reads up to 20 MB into memory per request with no concurrency cap (limit is 6/min per shop); N shops in parallel is N x 20 MB x base64 decode copies. The quota check (`used >= limit`) precedes the provider call and the counter increments after, so concurrent requests at the boundary can exceed it (max 6/min). Assistant daily counter is in memory (reset on restart; acknowledged in code).
Fix: global daily token/scan budget in DB, semaphore (e.g. 4) around provider calls and image decoding, require phone verification before AI on trial shops (S/M).

### 13. Unbounded growth and telemetry bypass (P2)
- `handleTelemetryCrash` limiter key is `shop|X-Device-ID`, where the device id is any client string (not validated in this handler): rotating the id gives unlimited 1 MB reports. Bodies are stored whole in `crash_reports`.
- `sync_log` stores every event payload as JSONB (sales are stored twice: tables plus log) with no compaction/retention, and `sync_events` grows forever. Pull is by seq so retention needs a floor cursor per device (a new device uses snapshot).
Fix: validate/limit device id, per-shop daily crash cap, truncate stack/message fields; add `sync_log` retention (e.g. keep 90 days, device cursor older than floor gets `410 resnapshot`) (S/M).

### 14. Update channel trust (P2)
`handlers/updates.go`: manifest `sha256` and binary both come from this server over TLS. The desktop therefore trusts the server completely; a server compromise (or a stolen deploy key / `UPDATES_DIR` write) gives code execution on every monoblok with a printer and cash drawer. Any free trial shop token can also download the binary (`requireAuth` only).
Fix: sign the manifest with an offline Ed25519 key, pin the public key in the desktop (also used for licenses already); keep the signing key off the server (M).

### 15. Backups (P2)
`tenantbackup` is well written (0600/0700, temp+rename, `fsync`, retention, optional `age` encryption) but: output dir is on the same host, encryption is optional (default plaintext of every shop's sales, debts and staff PIN hashes), there is no `pg_dump`/PITR in the repo, `baribiz-backup.sh` referenced in the deploy routine is not versioned, and `licenses.json` (finding 2) is outside. `tenantbackup/import.go` exists with tests, but there is no scheduled restore rehearsal or backup-age monitor/alert.
Fix: version the backup script, nightly `pg_dump` to off-host storage (object storage / second machine), require `TENANT_BACKUP_AGE_RECIPIENT` when dir set, Telegram alert when the newest backup is >26 h old, quarterly restore drill (M).

### 16. In-memory state (P2)
QR login requests, device-link codes, all rate limiters, assistant daily counter, analytics cache and the shop-blocked cache live in the process. Acceptable for one instance (the code says so). It means rolling deploys drop in-flight QR logins (45 s window) and reset brute-force counters, and blue/green or two instances would break pairing. Fine for 10 shops; record it as a constraint.

### 17. Bot only for the `default` shop (P2)
`sync.go:178-190`, `telemetry.go:97`, `telegram/bot.go` (`DefaultShop` everywhere): Z-report, intake, low-stock and crash alerts are sent only for events of shop `default`. With a SaaS signup flow and "10 shops" the other nine owners have no Telegram channel. Either bind a chat id per shop (`shop_chat(shop_id, chat_id)` + `/start <code>` link) or say in the docs that Telegram is owner-only (M).

### 18. Shutdown and timeouts (P3)
`main.go:145,152`: `Shutdown` waits 5 s, AI handlers allow 70-80 s; `log.Fatalf` in the serve goroutine skips deferred `store.Close()` / `bot.Stop()`. `WriteTimeout: 15s` (global) also applies to `sync/pull` (4 MB page) and snapshot over slow mobile links; only AI/assistant raise it via `ResponseController`. Telegram goroutines in `handleSyncPush` are not tracked. Sync is idempotent so a cut request is retried safely; this is polish.

### 19. Container and compose (P3)
`Dockerfile`: runs as root, no `HEALTHCHECK`, Go 1.22 base (EOL), `golang.org/x/crypto v0.31.0`, `pgx 5.7.2`. `docker-compose.yml`: publishes `8080` on all interfaces, plaintext DB `sslmode=disable` (fine inside the compose network), no `LICENSE_*`, `DEEPSEEK_API_KEY`, `TENANT_BACKUP_DIR`, `LICENSE_TRUST_PROXY` or volume for `licenses.json` (see 2). The production deploy is systemd, so this compose file is likely a trap for a future move.
Fix: align compose with production env, bind to `127.0.0.1:`, add USER and healthcheck, bump toolchain, run `govulncheck` in CI (S).

### 20. Minor auth points (P3)
- `/auth/register` (`auth.go:131-`) creates an account for an arbitrary phone number with a password without verification. Anyone with a shop token can squat a phone; the real owner then gets `invalid_credentials` on signup (`phone_taken`).
- `license.go isMobileDevice`: ids starting `mob-`/`baribiz-mob` skip device binding when `LICENSE_ENFORCE_SYNC=true`. The flag is off by default, so licensing is currently not enforced on sync at all (only revoke/block are).
- `signupAll` limit of 200/h is global: an attacker can exhaust it and block legitimate signups.

## Solid parts (do not touch)
- Tenant isolation: `db.ShopFrom(ctx)` from `requireAuth` only; client-supplied shop ids are never used; PKs are `(shop_id, id)`; all queries read have `shop_id` predicate; per-shop revoke by `shopBlocked`; session revoke scoped by shop (`RevokeSession ... AND shop_id`).
- Sync core: per-shop advisory lock with `lock_timeout` (seq in commit order, so cursors cannot skip), savepoint per event, poison-event rejection vs transient abort split via `isDataError`, `sync_events` + business-key `ON CONFLICT` double guard, refund direction, audit applied as delta (counted - expected), stock never taken from `product_upsert`, ledger as commutative sums, sale replay under a new event id does not re-move stock, and `skipLog` keeps no-op replays out of pull.
- Credentials: `bd1` tokens store only SHA-256, constant-time compare, UUID-validated lookup; web sessions hashed, `HttpOnly; Secure; SameSite=Lax`, Origin allow-list plus JSON content-type CSRF guard, absolute 30-day cap, no CORS on `/api/v1/web/*`.
- Brute force: reserve-before-verify limiter (no check/act race), per phone+IP, phone, IP (IPv6 /64), argon2 semaphore with 503, dummy hash for unknown phone (timing equalizer), body caps (4 KB auth, 8 KB license, 4 MB sync, 20 MB AI).
- QR login: pending state in memory, hashed keys, poll secret, 2-digit match shown only on the requesting device with 3 tries, single-delivery of credentials, state machine under one lock.
- Admin API: fail-closed unless `LICENSE_ADMIN_TOKEN` >= 32 chars, constant-time compare, failure limiter, license key redacted from logs (`logPath`). `/pair` loopback gate is strict (forwarding headers, Host, TCP peer, trust-proxy off).
- Update download uses `filepath.Base` and rejects separators (no traversal). AI input: magic-byte sniffing, size caps, consent, shop-hash-only logging, assistant never executes actions server-side. Startup refuses a missing/default `SYNC_TOKEN`. License store refuses to start on a corrupt file instead of resetting trials. `recoverMiddleware` and `securityHeaders` present; `openapi_test.go` checks the spec against the real route table.
- Tenant backup file handling (0600/0700, temp + `Sync` + rename, safe dir names).

## Suggested fix order
1. #4 add Postgres to CI (unlocks safe work on everything else).
2. #3 pairing token (security, small).
3. #1 debt summary (wrong money on the owner's screen).
4. #2 license registry: fsync + mandatory path + backup now; Postgres tables later.
5. #5, #7 small sync guards (LWW on product, accept-before-close).
6. #15 off-host `pg_dump` + encrypted tenant backups + stale-backup alert + restore drill.
7. #6 pending stock moves for unknown products.
8. #8 real timestamp columns, #9 schema_migrations + advisory lock.
9. #10-#13 token expiry, proxy/IP self-check, AI budget and concurrency cap, telemetry/sync_log retention.
10. #14 signed update manifest, #17 per-shop Telegram, #18-#20 polish.
