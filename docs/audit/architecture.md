# Architecture audit: BARIBR / Bari Biz! (area: `architecture`)

Read-only pass: grep/read only, no builds or tests. All paths are relative to `/Users/baxrom/ish_full/BARBIR_Project`. Anything I could not substantiate by reading the code path is left out or marked "not verified".

## Summary

The core design is sound: an outbox on the till, idempotent server ingest keyed by event id, a per-shop append-only `sync_log`, and stock moved only by commutative deltas. The desktop has no `unwrap`/`expect` in runtime code (checked by script). Money and quantity units (i64 so'm, base units, grams) are consistent across Rust, Go and Dart.

The weak points are not in the sale path. They are around it:

1. **Update channel**: a SHA-256 taken from the same server (or the same GitHub release) as the binary gives integrity but not authenticity. No code signing. No pre-update DB backup, no health check, no rollback.
2. **Silent failure modes**: a DB-open or migration failure makes the exe exit with no window. A rejected sale event is parked in `failed` with no UI and no requeue. A new kassa sending a new event type to an older server is rejected permanently.
3. **Contract drift**: three hand-written models, no shared schema, no contract test. There is already one real drift bug (REST product edit vs the desktop `Product` struct). Docs are partly wrong.
4. **Server conflict rule**: `product_upsert` is last-arrival-wins on the server. The protocol says newer `updated_at` wins, and that is what the kassas do, so the server catalog and the kassa catalog can diverge permanently.
5. **Delivery**: 124 commits since tag `v1.0.12` with the version never bumped. The server has no build stamp. The PostgreSQL tests (stock, ledger, multi-tenant) are skipped in CI. The host backup script and systemd unit are not in the repo.

## Findings table

| # | Sev | Area | Finding |
|---|-----|------|---------|
| A1 | P0 | Security / delivery | OTA update has no authenticity: SHA-256 comes from the same origin as the binary, no signature, no Authenticode. Compromising the server or the GitHub account pushes code to every till. |
| A2 | P1 | Resilience | `Database::open` failure (corrupt DB, failed migration after an update) makes the exe `return` silently (`desktop/src/main.rs:73-83`). No window, no message, no automatic restore. |
| A3 | P1 | Resilience | OTA install does not back up the DB, does not check for an open shift or unsynced outbox, and `BariBiz_old.exe` is deleted at the next start (`updater.rs`, `cleanup_previous_update`). A bad build cannot be undone from the app. |
| A4 | P1 | Contracts | Server accepts a `product_upsert` without `cost_price`/`is_active`, and `POST /api/v1/products` emits exactly that (`handlers/sync.go:666-690`). The desktop `Product` struct (`db/products.rs:7-36`) requires both, so every kassa drops the edit as Malformed (`remote.rs:442`). |
| A5 | P1 | Consistency | Server `product_upsert` `ON CONFLICT DO UPDATE` has no `updated_at` guard (`db/store.go:377-392`). Kassas use "newer `updated_at` wins". Out-of-order pushes leave the server catalog (phone, web, `GET /products`) different from the kassas. |
| A6 | P1 | Sync | Events the server rejects become `failed` in the desktop outbox (`db/outbox.rs:134`). No UI, no retry, no export, only a `warn!` (`worker.rs:320`). A server bug or version skew silently removes sales from the server's view. The phone also discards the payload of a rejected event (`sync_event.dart`, `FailedSyncEvent`). |
| A7 | P1 | Compat | Server `default:` rejects unknown event types permanently (`store.go` processEvent, "unknown event type"). A newer kassa or phone emitting a new type to an older server loses those events for good. The kassa side ignores unknown types correctly (`remote.rs:427`). |
| A8 | P1 | Delivery | Version never bumped: `desktop/Cargo.toml` says 1.0.12, 124 commits after the tag. `X-App-Version`, `is_newer_version` and support triage are meaningless. The server has no version/commit stamp. |
| A9 | P1 | Delivery | CI skips every `*_pg_test.go` (no Postgres service, `BARIBR_TEST_DATABASE_URL` unset, tests call `t.Skip`). The stock/ledger/tenant/session logic, the money-critical server code, is not run by CI. The owner cannot run it on the Mac either. |
| A10 | P1 | Server | Migrations run on every start (`store.go` `Connect`): no `schema_migrations`, no advisory lock, includes backfill UPDATEs, hand-numbered with a gap (006). Rolling restarts race; boot time grows with data. |
| A11 | P1 | Security | The LAN server (`0.0.0.0:8080`, plain HTTP, `sync/local_http/mod.rs:53`) accepts the shop sync token as its bearer. Anyone sniffing the shop Wi-Fi gets a token that reads every sale and cost in the cloud. |
| A12 | P2 | Security | `staff_upsert` syncs `pin_hash` (PBKDF2 100k, 4-digit PIN) through server, `sync_log`, pull and backups (`db/staff.rs:99`, `:985`). Docs say PIN hashes are "NOT synced". Offline brute force of 10^4 PINs is trivial for anyone who gets a hash. |
| A13 | P2 | Data at rest | SQLite DB, `backups/` (VACUUM INTO, 7 kept, only made at Z-report), `activation_code.txt`, the `sync_token` setting: all plaintext under `%LOCALAPPDATA%\BariBiz`, same disk. A disk failure loses DB and backups together. A shift that stays open produces no backup. |
| A14 | P2 | Consistency | Stock on a kassa is a running sum of deltas with no reconciliation. A lost event, or a deferred event dropped after 30 days (`remote.rs:214`), is never detected. |
| A15 | P2 | Multi-shop | Telegram alerts and bot only serve the `default` shop (`sync.go` push handler: `db.ShopFrom(ctx) == db.DefaultShop`). Shops 2..N get no alerts. |
| A16 | P2 | Licence | Licence registry is a JSON file (`license/store.go`), outside PostgreSQL and outside tenant backups. One signing seed derives both licence tokens and every shop sync token (`shoptoken.go`). No rotation story. |
| A17 | P2 | Deploy | `docker-compose.yml` is stale: no `LICENSE_SIGNING_KEY`, `LICENSE_ADMIN_TOKEN`, `DEEPSEEK_API_KEY`, `TENANT_BACKUP_DIR`, `AI_*`. Dockerfile builds `amd64`, real server is arm64 under systemd. `run-backend.bat:3` commits a default DB password. |
| A18 | P2 | Contracts | `SaleRecord` in Rust (`db/sales/mod.rs:300`) is both the local read model and the wire DTO, so any struct change changes the wire. No `schema_version` on events. |
| A19 | P2 | Docs | Docs lie in several places (section 6). `README.md` is one line. `CHANGELOG.md` stops at 2026-11-30. |
| A20 | P2 | Product | No data export (CSV/XLSX) anywhere. Uzbek-only UI. Printer settings chosen by dropping `printer_transport.txt` / `printer_language.txt` files. No per-till health page for support. |
| A21 | P2 | Maintainability | Giant files, plus a duplicated server store (`local_store.go`, 919 lines, a second implementation of sync semantics). `processEvent` is a ~450-line switch. |
| A22 | P3 | Hygiene | No `clippy`, `cargo audit`, `govulncheck`, dependabot; `web/` (Vue) not in CI; `dev_preview.rs` (474 lines) and `demo_seed.rs` live in the product source tree. |

## Details

### 1. Contracts: field-by-field comparison

Sources: `docs/SYNC_PROTOCOL.md`, `backend/internal/models/models.go`, `desktop/src/db/products.rs:7`, `desktop/src/db/sales/mod.rs:250-330`, `mobile/lib/models/*.dart`.

Units are consistent everywhere: money is i64 so'm (Rust `i64`, Go `int64`, Dart `int`, 64-bit on device); quantities are base units; measured goods are thousandths (g/ml/mm). The weighed line total `round_half_away(price*qty/1000)` is implemented separately in Dart (`mobile/lib/core/utils/formatters.dart:140`) and Rust (`desktop/src/weight.rs`); Go reads stored totals. There is no shared golden-vector test.

Mismatches found:

| Entity / field | Rust (desktop) | Go (server) | Dart (mobile) | Effect |
|---|---|---|---|---|
| product `cost_price`, `is_active` | required in `Product` (no `#[serde(default)]`) | optional by design (`parseProductUpsert` presence flags; `marshalProductPayload` deletes them) | always sent | **A4**: a REST/web product edit without them is dropped by every kassa |
| product `min_stock_qty`, `pack_qty`, `is_marked`, `created_at`, `updated_at` | required | zero-default | Dart defaults `min_stock_qty`=10, `pack_qty`=1, `category`="Ichimliklar" | a missing field means 0 on the server, 10 on the phone, a parse error on the kassa |
| product `category` default | applied in `apply_product` | applied in the REST handler only | applied | one constant in three places |
| product `unit` / `is_weighed` | `unit_of()` | `NormalizeUnit` | `normalizeUnit` | same rule written three times; matches today, no shared test |
| product `expiry_date`, `expiry_days` | not in struct | read-only on GET, deleted from event | read, stripped before send | correct, but only by convention |
| sale item `is_weighed` | sent when true | not in `SaleItemRecord` | n/a | silently dropped; server derives from product |
| sale item `unit` | `skip_serializing` | absent | n/a | server cannot show the unit of a historical line |
| sale `payment_method` | enum (cash/card/debt) | free `string` | n/a | not validated server-side; `Split()` guesses from it for old senders |
| sale `refund_of_sale_id` | exists locally | not in payload | n/a | refund link lost (documented) |
| shift local columns `opening_expected`, `open_note` | exist locally | not in `Shift` | n/a | not synced, so the server cannot show them |
| `staff_upsert` | `pin_hash` synced | stored and logged | n/a | doc says not synced (A12) |
| event types | emits `shift_open`, `cash_op`, `handover_accept`, `staff_upsert` | handles them | n/a | `SYNC_PROTOCOL.md` list of event types omits these |
| customers / suppliers | local tables | tables | n/a | no creation event; a customer without a ledger line never reaches the server (documented) |
| timestamps | RFC3339 with local offset | `TEXT` + `baribiz_safe_ts` | UTC ISO | mixed offsets; `remote.rs newer()` falls back to string comparison if parsing fails |

How to stop the drift (cheapest first):
1. **Golden-vector contract tests.** One `contracts/` folder of JSON fixtures: per event type a full, a minimal-old-sender and a newest payload. The Rust test deserialises every fixture into the real wire struct. The Go test pushes every fixture through `ProcessSyncBatch` and the snapshot encoder. The Dart test runs every fixture through `fromJson`. Add weighed-rounding vectors in the same folder. This alone catches A4. Effort M.
2. **One schema source.** Write event payloads as JSON Schema (or reuse the OpenAPI components in `backend/api/openapi.yaml`, 2717 lines) and validate fixtures against it in all three test suites; generate Go structs if wanted. Keep a hand-written Rust wire DTO per event, separate from DB read models. Effort M-L.
3. **Versioned events.** Add `"v": 1` to the outbox envelope. The server accepts and stores unknown versions/types verbatim and only rejects what it knows is malformed. Effort S.
4. Put "required vs optional on the wire" in one table in `SYNC_PROTOCOL.md` and test against it.

### 2. Versioning and compatibility

- **Old kassa vs new server.** The additive-field policy works: optional fields, `UnmarshalJSON` defaults (`models.Shift`), presence flags for product fields. There is no server-side `min_app_version` and no way to tell an old kassa "update first". `mandatory` in the OTA manifest is parsed and discarded (`updater.rs`, `#[allow(dead_code)]`).
- **New kassa vs old server/phone.** The kassa ignores unknown pulled event types (`remote.rs:427`). The server does not (A7). The phone parses defensively (`fromJson` defaults) so extra fields are safe. The LAN path (phone to till) has no version negotiation.
- **Desktop DB migrations** (`desktop/src/db/mod.rs`): `execute_batch(migrations.sql)` plus a chain of `ALTER TABLE ... ADD COLUMN` guarded by `column_names`. No `PRAGMA user_version`, no backup before migrating, no "DB is newer than this exe" check. Every change so far is additive with a default, so an older exe still opens a newer DB, but nothing enforces it. A failed step returns `Err` from `open`, which `main.rs:73-83` turns into a silent `return` (A2).
- **Server migrations**: re-run at every boot (A10). Additive and idempotent today. A destructive change (drop/rename) cannot be expressed safely.
- **Rollback.** Server: `/opt/baribiz/baribiz-server.prev` plus an additive schema, so rollback works by accident of design. Till: `upg2.ps1` (outside the repo) backs up and swaps. In-app OTA has none (A3). Phone: re-install the APK.

### 3. Source of truth and consistency model

- **Stock**: owned by no single node. The server and every kassa hold the same sum of deltas. This converges (deltas commute) and tolerates offline, but there is no drift detector (A14). Proposal: each kassa periodically emits a `stock_checksum` event (per-product `stock_qty` or one hash); the server compares with its own sum and alerts on the products that differ.
- **Prices / catalog**: in theory last edit wins. In practice A5: the server applies by arrival, the kassas by `updated_at`. The phone sends the whole row from its cache (`app_controller_catalog.dart:157-175`, including `cost_price` and `sale_price`), so a stale phone cache overwrites a newer price when an unrelated field is edited. Fix: `WHERE EXCLUDED.updated_at >= products.updated_at` on the server (the staff upsert already does this, `store.go:564`), and ideally a field-level `product_patch` event.
- **Clocks**: `updated_at` comes from the editing device. A wrong Windows clock wins or loses all conflicts. Stamp on the server at accept time; keep the device time as a separate field.
- **Shifts**: local to a kassa; only closed shifts reach the server. An open shift on a dead kassa has no server trace (its sales do).
- **Staff PINs**: synced hashes, last writer wins by `updated_at` (`db/staff.rs:985`).
- **Two kassas**: sale ids are UUID v7, so no collisions. `receipt_number` is per device and the display `K<n>-<local>` relies on `kassa_no` being unique. I found no uniqueness enforcement of `kassa_no` per shop (the registry only caps at 20 devices). Not verified end to end: two tills left on default "1" would show ambiguous receipt prefixes.
- **Multi-shop tenancy**: every table carries `shop_id`; `multitenant_test.go` exists but is PG-only and skipped in CI (A9). Accounts, licences and trials are global in a JSON file (A16). The legacy `SYNC_TOKEN` maps to shop `default`, which is also the only shop with Telegram (A15). I did not audit every SQL statement for a missing `shop_id` filter.

### 4. Security architecture

**A1. Update integrity (P0).** `desktop/src/updater.rs`:
- Go-server path: manifest (version, URL, SHA-256) and binary both come from `/api/v1/updates/*` on one host (`same_host` check). Whoever controls the server or `UPDATES_DIR` controls both. `latest.json` even auto-computes the SHA when empty (`handlers/updates.go`).
- GitHub fallback: the `.sha256` asset is fetched from the same release as the exe. Whoever can publish a release can publish both. The repo in `GITHUB_RELEASES_LATEST` is `Vafoyev/BARBIR_Project`; confirm that is an account you control.
- Scenario: attacker gets the VPS or a GitHub token, drops a malicious `BariBiz.exe` plus a matching manifest. Each till shows "update"; one click replaces the till binary, which has the DB, printer and LAN access.
- Fix (S-M): the desktop already links `ed25519_dalek`. Add a separate update-signing Ed25519 key (offline, not the licence seed), embed its public key in the exe, publish `BariBiz.exe.sig`, verify before the `rename`. Add Authenticode signing later (certificate cost, M). Keep SHA-256 as a corruption check. Add `min_version`/`channel` to the manifest and honour `mandatory` or remove it. Also note the manifest is global: a bad release reaches every shop on the next hourly check; add a per-shop or percentage rollout field.

**A3. Install procedure.** No `backup_database` before the swap, no check for an open shift or drained outbox, and `_old.exe` is removed at the next start, so a successful-but-broken update has nothing to roll back to. Fix: keep `_old` until the new exe has run N minutes without a crash flag; add a `--self-check` that opens the DB and exits 0; a launcher or the new exe swaps back on failure. Effort M.

**A12. PINs.** `db/security.rs`: PBKDF2-SHA256, 100 000 iterations, 16-byte random salt, constant-time compare, persisted lockout (5 tries, 30 s). The iteration count is below current OWASP guidance for passwords, but with a 4-digit PIN the entropy is the limit, not the KDF. Exposure is wider than documented: `staff`, outbox, server `staff`, `sync_log` payloads, tenant backups, and the till itself (a cashier with file access can copy `baribiz.db` and brute-force offline to learn the owner PIN, then see cost prices). Fix: do not send `pin_hash` to phones/web through pull; consider per-shop pepper; correct the docs. Effort S (docs) / M (scoping).

**A11. LAN server.** `sync/local_http/mod.rs:254-273`: the same shop token authenticates cloud and LAN. Firewall rule is `profile=private` only (good). Fix: a separate, revocable LAN token created at pairing; the cloud token never crosses the LAN. Effort M.

**A13. Data at rest.** Plaintext DB and backups, no ACL hardening beyond the per-user `%LOCALAPPDATA%` default. Backups only at Z-report and pruned to the newest 7 by name. Fix: scheduled daily `VACUUM INTO` regardless of Z, a second copy elsewhere (USB or encrypted upload with age, which the server tooling already uses), and a "last good backup" indicator in Sozlamalar. Effort S-M.

**Secrets.** `git grep` for key shapes found no live keys. The one committed secret-like value is the default DB password in `run-backend.bat:3` (`baribiz_strong_pass_2026`). Real secrets live in `/etc/baribiz.env` on the server (per the deploy notes), which is correct. `LICENSE_SIGNING_KEY` doubles as HMAC root for all shop tokens: rotating it logs out every shop and invalidates licences, and the public key is compiled into the exe, so rotation needs a documented procedure (A16). The DeepSeek key is server-only; receipt images go to a third-party processor, which `docs/legal` should state.

**Admin access.** Licence admin endpoints use a static bearer `LICENSE_ADMIN_TOKEN` (no audit log table found; rate limiting of these routes not verified). Web accounts use argon2 with per-phone/IP failure limits (`handlers/authguard.go`), which looks solid.

**Licence/activation.** Ed25519-signed token, device-bound, clock-rollback guard (`license/data_anchor.rs`), server-side trial by fingerprint. Solid; weak spots are rotation and the JSON-file registry.

### 5. Delivery

- CI (`.github/workflows/ci.yml`): Go gofmt/vet/test, Windows `cargo test --locked`, Flutter analyze/test, installer-vs-Cargo version check. Missing: Postgres service for `*_pg_test.go` (A9), `cargo clippy`, `cargo fmt --check`, `cargo audit`, `govulncheck`, the `web/` project, an installer build, a release job.
- Releases: the optimized exe is manual (`workflow_dispatch`), the installer is built outside CI, and nothing produces `BariBiz.exe.sha256` although the GitHub updater path requires it. Effort M for a tag-triggered `release.yml` that builds exe, installer, `.sha256`, `.sig` and manifest.
- Reproducibility: `Cargo.lock` committed and `--locked` used (good). The Dockerfile pins `golang:1.22-alpine` and builds amd64 although production is arm64.
- What breaks a customer silently on update: A2, A3, A8, A7. Per the deploy notes the till runs the `exe.yml` "fast" profile (no LTO, no tests) from a manual dispatch, so what runs is not the tested release profile.
- Monitoring: crash logs go to `POST /telemetry/crash` and are stored; nothing alerts on them (Telegram only for the default shop). A `failed` outbox count is only logged locally (A6). No server `/version`. `/health` exists; no external uptime check evident.
- Backups and restore drills: the server has `tenantbackup` (ndjson.gz, optional age, keep 14) and `cmd/tenantrestore`, a good design. But `TENANT_BACKUP_DIR` is not in `docker-compose.yml`, the host script `baribiz-backup.sh` is not in the repo (grep finds no reference), no off-host copy is described and no restore drill is documented. Till side: restore from `backups/` is a manual file copy with no in-app flow.

### 6. Repo hygiene and maintainability

Biggest non-generated files (lines): `desktop/ui/main.slint` 2077, `desktop/src/db/remote.rs` 1520, `backend/internal/db/store.go` 1215, `desktop/src/db/intake.rs` 1179, `desktop/src/db/products.rs` 1175, `desktop/src/db/tests.rs` 1131, `desktop/src/hardware/printer.rs` 1073, `desktop/src/db/staff.rs` 1051, `desktop/src/callbacks/kirim.rs` 1033, `desktop/src/sync/worker.rs` 976, `mobile/lib/features/warehouse/product_form_sheet.dart` 949, `backend/internal/db/local_store.go` 919, `mobile/lib/features/auth/login_screen.dart` 898.

Why they hurt:
- `store.go` `processEvent` (one switch, ~450 lines) mixes decoding, SQL, stock math and alert side effects. Each new event type edits it, and the PG-only tests are its only guard (A9).
- `local_store.go` reimplements the sync semantics for the single-shop JSON mode (A21), and unit/expiry needed a second file (`units_expiry_local.go`). Every protocol change must be done twice. If production is PG-only, as `cmd/server/main.go` and the deploy notes suggest, delete or freeze it.
- `remote.rs` (event apply, deferred queue, customers/suppliers), `printer.rs` and `main.slint` hold many unrelated responsibilities and are slow to review.

Docs that lie:
- `CLAUDE.md` tree lists `desktop/src/db/sales.rs` (now `sales/`), `admin/` (empty; the Vue project is `web/`) and `mobile/lib/core/models` (it is `mobile/lib/models`).
- `SYNC_PROTOCOL.md`: the event type list omits `shift_open`, `staff_upsert`, `cash_op`, `handover_accept`; "PIN hashes NOT synced" contradicts `staff_upsert`; "Stock-only changes never bump `updated_at`" contradicts `store.go:458, 651, 701`, which set `updated_at` on sale, writeoff and audit stock updates (harmless today only because of A5, which would matter once the guard is added: stock events would then block a legitimate older price edit, so use a separate column).
- `docker-compose.yml` vs the real deploy (A17). `README.md` is one line. `CHANGELOG.md` last entry 2026-11-30 although units, expiry, cashier shifts and split payment shipped since.

Test coverage gaps in the riskiest areas:
- Server stock/ledger/tenant tests exist but are skipped in CI (A9).
- Updater: tests cover SHA and semver only. Nothing tests `download_and_install_update` rollback or "update with an open shift".
- DB open failure path: untested; the silent `return` has no test.
- Cross-implementation contract tests: none (section 1).
- Hardware: Windows-only printer paths compile in CI but per-shop quirks are not captured as fixtures.

### 7. Product risks for many shops

- **Hardware variance.** `printer_transport` (`usb`/`spooler`) and `printer_language` (`tspl`/`escpos`) are set by dropping text files in the data folder (`main.rs:116-135`), and the memory notes say the XP-Q371U needs direct USB + TSPL. At 10 shops this is a support burden. Fix: a printer wizard in Sozlamalar (list queues, test print per mode, save a named profile) and report the profile in the device registry. Effort M.
- **Localisation.** Strings are hardcoded Uzbek Latin in Slint, Rust and Dart. Russian is widely expected in Uzbek retail and no string table exists. Effort L; start with a translation indirection for new strings.
- **Support tooling.** Available: crash reports, device list, session revoke. Missing: one page per till showing app version, DB size, last backup, outbox pending/failed, printer profile; a "send me your log" action. Effort M.
- **Data export.** No CSV/XLSX export for sales, stock, debts (grep over desktop and mobile found none). Accountants and tax checks will ask. Effort S-M; the server already holds the data per shop.
- **Telegram per shop (A15).** The bot serves one owner chat; other shops need per-shop chat linking.
- **Licence ops.** Static admin token, JSON registry, no renewal tooling. Fine for 5 shops, risky at 50.

## Solid parts (do not touch)

- Outbox pattern: mutation plus outbox row in one SQLite transaction; batch retry; poison-event isolation (`worker.rs isolate_failed_batch`); exact `accepted_ids`/`rejected_ids` on the server (per-event savepoints and a per-shop advisory lock so `seq` is commit-ordered, `store.go processSyncBatch`).
- Server idempotency at three levels (`sync_events`, `sync_log` unique, sale `ON CONFLICT`) and "the same sale under a new event id does not move stock twice".
- Stock only through delta events, no clamping, deferred events for unknown products, cursor-reset safety (`latest_seq`).
- Money/quantity as i64 everywhere; cost snapshot per sale item; the weighed-goods model.
- No `unwrap`/`expect` in desktop runtime code (script check over non-test sections).
- Licence design (Ed25519 offline verify, device binding, clock-rollback guard); persisted PIN lockout; constant-time compares; the updater never sends the bearer to a foreign host.
- Tenant backup format (REPEATABLE READ, footer counts, optional age, restore tool re-keying rows).
- Test volume on the desktop DB (stock rules, split payment, weighed, staff, outbox) and Go handlers.

## Target architecture (one page)

```
 Till (Rust/Slint/SQLite)            Server (Go/PG)                         Phone (Flutter)
 +-----------------------+  push   +--------------------------+  pull    +------------------+
 | read models (DB rows) | ------> | ingest: validate against | <------- | owner/warehouse  |
 | wire DTOs (versioned) |         | JSON Schema v1..vN       |          | same DTO fixtures|
 | outbox + failed queue | <------ | idempotent by event id   | -------> |                  |
 |  with UI + requeue    |  pull   | sync_log (append-only)   |  push    +------------------+
 | stock checksum events |         | product LWW by updated_at|
 | daily backup + restore|         | stock reconcile + alerts |
 +-----------^-----------+         | schema_migrations table  |
             | signed update       | licence in PG, key rotate|
             | (Ed25519 + Authent.)| per-shop Telegram        |
             +---------------------| /version, /health, alerts|
                                   +--------------------------+
 Shared: /contracts (JSON fixtures + schema + golden math vectors) tested in Rust, Go and Dart CI jobs.
 Release: tag -> CI builds exe + installer + sha256 + sig + manifest -> canary shop -> all shops.
```

Principles: the server is the ordered log and kassas are replicas; every event is versioned and idempotent; unknown events are stored, not rejected; every failure the cashier cannot see is surfaced (failed outbox, DB open error, backup age); every binary a till runs is signed and reversible.

## Suggested fix order (phased roadmap)

**Phase 0 (this week, small, high value)**
1. A4: `#[serde(default)]` on `cost_price`/`is_active` (and any other field the server treats as optional) in the desktop wire struct, plus a fixture test. Effort S.
2. A8: bump `Cargo.toml`, `BariBiz.iss`, `pubspec.yaml` on every deploy; add `-ldflags "-X main.version=..."` and a `/version` on the server. Effort S.
3. A2: show a visible error and offer "restore latest backup" when `Database::open` fails. Effort S-M.
4. A5: add the `updated_at` guard to the server `product_upsert` conflict clause (and keep stock-only writes off the same column). Effort S.
5. A9: add a `postgres:16` service to the `backend` CI job and set `BARIBR_TEST_DATABASE_URL`. Effort S.
6. A7: server stores unknown event types in `sync_log` and accepts them instead of rejecting. Effort S.
7. Fix docs (`SYNC_PROTOCOL.md`, `CLAUDE.md` tree, `docker-compose.yml` or delete it); remove the password from `run-backend.bat`. Effort S.

**Phase 1 (before shop #3)**
8. A1/A3: Ed25519 update signature, keep `_old`, pre-update backup, self-check and auto-rollback, tag-driven `release.yml`. Effort M.
9. A6: failed-events screen on the till (count, reason, requeue/export); phone keeps the payload of rejected events. Effort M.
10. A10: `schema_migrations` table with an advisory lock on the server; `PRAGMA user_version` and a refuse-if-newer guard on the till. Effort M.
11. A13: scheduled backups independent of Z, second location, "last backup" indicator. Effort S-M.
12. A15 per-shop Telegram, A20 CSV export, per-till health page. Effort M each.

**Phase 2 (refactor as you grow)**
13. `/contracts` fixtures and schema-validated DTOs; separate wire DTOs from read models; event `v` field. Effort M-L.
14. Stock checksum events and a server drift alert (A14); server-stamped conflict timestamps. Effort M.
15. Split `processEvent` per event type; delete or freeze `local_store.go`; split `remote.rs`, `printer.rs`, `main.slint`. Effort L.
16. Separate LAN token (A11), scope `pin_hash` events (A12), move the licence registry into PG with a key-rotation plan (A16). Effort M each.

**Leave alone**: outbox/ingest core, stock-by-delta model, licence token format, tenant backup format, the i64 money model, the no-`unwrap` discipline.
