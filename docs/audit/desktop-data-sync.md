# Audit: desktop-data-sync

Scope: `desktop/src/db/*`, `desktop/src/sync/*`, `desktop/src/license/*`. Read-only review. Nothing was built or run. I checked each finding against the surrounding code. Backend behaviour is cited only where the desktop depends on it.

## Summary

The core design is sound. Every local mutation writes its effect and its outbox row in one SQLite transaction. Applying a remote event, recording its id and advancing the cursor are also one transaction. Event ids are UUID v7 and double as idempotency keys on both desktop and server. Stock moves only through commutative deltas, so out-of-order delivery converges. The pull path survives a server-log reset. Poison events are parked, not looped.

The weak points are at the edges, in four groups:

1. **Failure classification in the push loop.**
   - Any 4xx that is not 401/402/403 is treated as "this event is bad". After 8 cycles (about 25 s) the event is parked as `failed` forever, and nothing surfaces or retries it.
   - Any 5xx blocks the whole queue with no per-event isolation.
2. **Trust placed in unauthenticated or remote data.**
   - A remote timestamp can lock sales on every kassa through the license clock anchor.
   - PIN hashes travel to the cloud inside `staff_upsert`, and any token holder can overwrite the owner PIN.
   - The shop-wide token is also the LAN token over plain HTTP.
3. **"Own events are ignored" as an invariant.** It breaks on a restored or cloned database.
4. **Durability and operations.**
   - `synchronous=NORMAL` loses committed sales on a power cut.
   - The Z-close backup runs on the UI thread.
   - There is no schema version.
   - Several tables are unbounded.

## Findings

| # | Sev | Title | Where |
|---|-----|-------|-------|
| 1 | P0 | Transient 4xx (429/404/408/409/413) parks healthy events as `failed` for good. Nothing retries or shows them. | worker.rs:280-306, 592-633; outbox.rs:94-113; mod.rs:56 |
| 2 | P1 | A 5xx caused by one event blocks the whole outbox with no isolation and no attempt counter. | worker.rs:292-296 |
| 3 | P1 | `synchronous=NORMAL` in WAL mode: a power cut loses the last committed sales and outbox rows. | mod.rs:262 |
| 4 | P1 | Remote `created_at` feeds the license clock anchor. One phone with a wrong clock locks sales on every kassa. A dead RTC does the same offline. | remote.rs:700-703; license/data_anchor.rs:19-24, 98-105; license/mod.rs clock_verdict |
| 5 | P1 | "Ignore events from my own device_id" breaks after a DB restore or a cloned disk image. Stock diverges silently. | remote.rs:159; worker.rs:188-192 |
| 6 | P1 | `staff_upsert` ships `pin_hash` to the cloud. Any token holder can overwrite the owner PIN hash on all kassas. | staff.rs:75-100, 985-1025 |
| 7 | P1 | Sale is refused when local stock is 0 or negative. With async stock deltas and unrecorded intakes, a real customer at the till is blocked. | sales/checkout.rs ~126-140 |
| 8 | P2 | The shop token is the cloud credential and also the LAN bearer over plain HTTP on `0.0.0.0:8080`. The license token is echoed back in response headers. | local_http/mod.rs (token check, `write_json_response_licensed`) |
| 9 | P2 | DataMatrix anti-resell (`sold_markings`) is per kassa. Remote sales never write it. Two kassas can sell the same code. | remote.rs:795-818; checkout.rs |
| 10 | P2 | Backup runs on the UI thread, in the same disk folder as the DB, and contains tokens and PIN hashes. Backups are not tested for restore, and no restore path exists in the app. | callbacks/shift.rs:178-182; maintenance.rs:7-19 |
| 11 | P2 | "Reset" and demo seed wipe local data only. They delete the pending outbox, keep the cursor and applied ids, and leave the server untouched. `seed_demo.flag` wipes a production DB on next start. | maintenance.rs:222-255; main.rs:73-75, 132-138; demo_seed.rs:82 |
| 12 | P2 | The pull loop stops forever on any apply error that is not Validation or Constraint. There is no skip, backoff or visibility. | worker.rs:573-577; remote.rs:172-182 |
| 13 | P2 | Catalog snapshot and seed use `limit=2000`. A shop with more products silently never converges. The seed re-pushes up to 2000 events every cycle while the server list is empty. | worker.rs:372, 383-413 |
| 14 | P2 | Customer and supplier balance is clamped on the kassa (`max(0)`). Out-of-order or concurrent ledger lines make balances diverge permanently across kassas and the server. | remote.rs:940 |
| 15 | P2 | LWW by wall-clock `updated_at` for products and staff. A kassa with its clock ahead wins forever. Remote `created_at` strings are stored verbatim (mixed `Z`/`+05:00`/naive) and compared as strings. | remote.rs:432-440, 502; analytics/range queries |
| 16 | P2 | No `PRAGMA user_version`. Migrations are "inspect columns, ALTER". If `open` fails, the app exits silently. There is no pre-migration backup and no auto-recovery from `backups/`. | mod.rs:90-116, 136-256; main.rs:77-90 |
| 17 | P2 | Unbounded growth: `failed` outbox, pending `crash_logs` (a WARN per bad event), `applied_remote_events`. Pruning runs only at start-up. | outbox.rs:7-26; crash_logs.rs |
| 18 | P3 | Outbox order is `created_at` (wall clock), not insertion order. A clock step makes pushes arrive out of order. Harmless today because deltas commute, but `product_upsert` ordering relies on `updated_at`. | outbox.rs:39-47 |
| 19 | P3 | `audit` and `stock_adjust` match `id = ? OR barcode = ?`. A mismatched id and barcode can hit two rows. | remote.rs:838-846 |
| 20 | P3 | `PRAGMA auto_vacuum=INCREMENTAL` has no effect on existing DBs without a one-off `VACUUM`. | mod.rs:266; maintenance.rs:73 |

## Details

### 1. P0: transient 4xx permanently parks sales (worker.rs:280-306)

The push path classifies responses like this:

- 401/402/403: credentials problem, no attempt counted.
- 5xx: transient.
- Everything else, including 408, 409, 413, 429 and 404: a deterministic fault of the events.

For a batch of more than one event, `isolate_failed_batch` re-sends each event alone. Every non-2xx there calls `mark_outbox_attempt_failed`. That sets `status = 'failed'` once `attempts + 1 >= MAX_OUTBOX_ATTEMPTS` (8). The loop runs every 3 s while pending, so 8 cycles take about 25 s.

`docs/SYNC_PROTOCOL.md` says push is limited to 120 req/min per shop and answers `429` with `Retry-After`. The isolation step multiplies requests: 50 events in one batch become 50 single requests. After a night offline, or with 3 kassas catching up, this crosses the limit.

Failure scenario:
1. A kassa has 300 pending events after an outage.
2. The first batch of 50 returns 429.
3. The desktop isolates it and sends 50 more requests, which also get 429 and each consume an attempt.
4. Eight cycles later, the first 50 or more sales are `failed`.

Other transient 4xx cases:
- A proxy or deploy window returning 404/502-as-4xx.
- A 409 `too_many_devices` for a freshly added kassa.
- A 413 on a large batch, which is then re-sent one by one (acceptable).

`failed` rows are never re-queued. The only reference is a `warn!` on `failed_outbox_count` (worker.rs:320). There is no UI and no retry function (grep for `SET status = 'pending'` finds none). Those sales never reach the server, so Telegram, the owner dashboard and other kassas' stock miss them. The local copy still exists, but there is no way to resend it.

Fix (S/M):
- Only 400, 413 (single-event) and 422 count against an event. Honour `Retry-After` for 429/503, and treat 408, 425, 429, 404 and 409 as transient.
- When a response is 4xx, do not isolate on 429.
- Add a "retry failed events" action that moves `failed` back to `pending`, plus an Ombor badge showing the failed count.
- Optionally auto-retry `failed` events every few hours with a long backoff.

### 2. P1: 5xx head-of-line blocking (worker.rs:292-296)

The comment says the server now reports malformed events through `rejected_ids`. Any other server bug is a 5xx (a Postgres error on a single payload, a NUL byte, an unexpected type panic). For such a bug the desktop:
- marks the whole batch with `note_outbox_error` (no attempt),
- sets offline,
- retries the same 50 oldest events every 3 s forever.

One poisonous event at the head stops all newer sales and stock deltas from ever syncing. The `isolate` logic exists but only for 4xx.

Fix (S): on a 5xx for a batch larger than 1, bisect or isolate too, with a separate "server-error count" per event. Park it as `failed` (visible, retryable) after N consecutive 5xx on the single event while its neighbours succeed. Keep "all events fail" (outage) distinguishable by checking that at least one single event succeeds.

### 3. P1: `synchronous=NORMAL` (mod.rs:262)

In WAL mode with NORMAL, a commit is durable against an application crash but not against a power cut or OS crash. The last transactions can disappear after the WAL is recovered. The database stays consistent, but the sale, its stock change and its outbox row are all gone together. The monoblok runs on shop mains power, and the receipt has already been printed (and possibly fiscalised).

CLAUDE.md prescribes NORMAL, but for a till the checkout path is worth the cost.

Fix (S): use `synchronous=FULL`, or set FULL only around `complete_sale`, shift close and intake. A POS write rate is trivial, so the fsync cost is negligible.

### 4. P1: remote and local clock feed the license lock (license/*)

`data_anchor::floor` takes the newest `created_at` of `sales`, `stock_intakes` and `shifts`. If `real_now + 48h < floor`, the state is `ClockTampered` and `allows_sales()` is false (checked on every cart add and in `complete_sale`).

`stock_intakes.created_at` for a remote intake is copied verbatim from the event payload (remote.rs:700-703):

```
let created_at = match str_of(v, "created_at") { "" => now.clone(), c => c.to_string() };
```

Scenarios:
- **(a)** A phone or kassa with a wrong clock sends a `stock_intake` dated 2030. Every kassa that pulls it gets a 2030 intake row. The next `current_state` returns `ClockTampered` on every kassa, and sales stop. Recovery needs a successful licence refresh (`server_verified`, which sets `skip` rowids). That is not guaranteed offline or promptly.
- **(b)** Dead CMOS battery on the monoblok, so the clock restarts at a past date after a power cut. Real now is behind the newest sale by more than 48 h, which locks selling until the clock is fixed or the machine is online. A past clock also pushes new rows below the anchor.

Fix (S/M):
- Never trust payload timestamps for local ordering. Clamp `created_at` of remote rows to `min(payload, now)`.
- Exclude remote-sourced rows from the anchor, for example with a `source` column or by checking only rows with `device = own`.
- Make the lock soft for a short window: a banner and "sell anyway for today with owner PIN", then re-evaluate online.

### 5. P1: own-device ignore (remote.rs:159)

`apply_remote_event` marks an event `Ignored` when `ev.device_id == own_device_id`. This assumes the local DB already contains its effects. That fails in three cases:

- **Restore from backup:** the file in `backups/` is older. Its cursor and `applied_remote_events` are older too. The replay marks every own event after the backup as Ignored. The kassa's own sales, intakes and writeoffs since the backup are never re-applied, so stock stays wrong forever. There is also no sale row for those receipts.
- **Cloned disk image to a second monoblok:** `device_id` is a DB setting. Both machines pull with the same id, so the server excludes "own" events and each never sees the other's sales. Stock diverges silently. The licence fingerprint binds the machine, but `device_id` is not tied to it, and the 20-device limit never trips.
- **Re-created DB with the same `device_id`** is not possible, since it is regenerated. This case is fine.

Fix (M):
- Derive or verify `device_id` against the machine fingerprint. Regenerate it when the machine GUID differs from the one stored with it.
- On restore, reset the cursor and applied-id table, and replay own events too. Apply own events only when their effect is missing: for sales, check `sales.id`; for intakes, `stock_intakes.id`.
- Provide an explicit "restore from backup" function that does this, and verify it with a test.

### 6. P1: `pin_hash` in synced events (staff.rs:75-100, 985-1025)

`emit_staff` queues `{id, full_name, role, pin_hash, ...}` as `staff_upsert`. The hash goes to the cloud `sync_log` and tenant backup (plain gzip unless the age recipient is set), and to every device on pull. The protocol doc's coverage table says "PIN hashes: NOT synced (by design)", which contradicts the code.

The hash is PBKDF2 with 100k iterations over a 4-digit PIN. That is 10,000 candidates, so it is brute-forced in minutes.

`apply_staff_event` accepts any `staff_upsert` with a newer `updated_at`, and for the owner id it writes `settings.ombor_pin` and `pin_configured`. Any holder of the shop token can:
- create or overwrite an `egasi` staff row with a hash of their choosing, or
- replace the owner PIN on all kassas.

The token is held by every phone (it comes from the pairing QR). A cashier who pairs a phone can therefore unlock Ombor, read cost prices and run reset. The cashier role is meant to be unable to see cost prices, but the pull stream already carries `unit_cost` in `stock_intake`.

Fix (M):
- Do not sync PIN hashes. Use a server-managed staff table with role-based events, or sign staff events with an owner key.
- At minimum, accept `staff_upsert` for the owner id or role `egasi` only from the device that created the owner row.
- Document the shop token as full-trust, and give phones a lower-privilege token (no staff events, no cost fields) if cashiers can pair.

### 7. P1: sale refused on stale or negative stock (checkout.rs ~126-140)

`complete_sale` returns "Omborda qoldiq qolmagan" when `stock_qty <= 0` and "yetarli qoldiq yo'q" when the cart exceeds stock. The check runs on the local row only. Remote deltas arrive on a 3-8 s poll. Stock can also be wrong because an intake was never entered, or because a remote audit/sale was applied.

The docs say stock may go negative by design, but the till cannot sell what the system thinks is 0, and there is no override. Two kassas can still oversell the last unit in the same second. That is acceptable, and the stock delta converges.

Fix (S): allow an owner/Omborchi-PIN override ("sotish, qoldiq 0") that sells and logs a WARN, or make the check a warning for kassir with a reason code. Keep the hard block only for marked items.

### 8. P2: shop token over plain HTTP LAN

`local_http/mod.rs` accepts `Bearer <shop token>` or the legacy token over HTTP on `0.0.0.0:8080`. The shop token is the same one that authenticates the cloud push/pull/restore calls. Anyone on the shop Wi-Fi who sniffs one request gets a credential valid against the cloud. `write_json_response_licensed` also echoes the licence token to every authenticated LAN client.

Fix (S/M): use a separate LAN-only token (issued with the QR, scoped to the endpoints the phone needs), and drop the licence token from LAN responses.

### 9. P2: `sold_markings` not shared (remote.rs:795-818)

`apply_sale` ignores `marking_code`. Kassa B never learns that kassa A sold code X. The rule "never sell the same DataMatrix twice" holds per kassa only. The server derives the table from `sale_items.marking_code`, but nothing consults it before a sale.

Fix (S): in `apply_sale`, insert `sold_markings` (`INSERT OR IGNORE`) from the payload items.

### 10. P2: backup practicalities

- `finish_closed_shift` calls `backup_database` synchronously on the UI thread (shift.rs:178-182). `VACUUM INTO` holds the DB mutex for its whole duration, and so does the following `PRAGMA optimize`. A large DB freezes the till at Z-close.
- The backup folder is `data_dir/backups`, on the same disk. A dead disk loses both.
- Backups contain `shop_sync_token`, `sync_token`, `license_token` and PIN hashes in plain `.db` files.
- The filename has second resolution. Two backups in one second fail ("output file exists"). The error is only shown in a toast.
- `prune_old_backups` keeps 7 by name. Fine.
- There is no restore flow and no test that a backup opens (finding 5).

Fix (S/M): run the backup on a worker thread. Add a second destination (USB drive or the server). Exclude the secret settings or encrypt the file. Add `PRAGMA quick_check` on the produced file.

### 11. P2: reset and demo seed

`reset_all_business_data` deletes products, sales, intakes, customers, suppliers, shifts and the **pending outbox** in one transaction (after a backup). It leaves `applied_remote_events`, `deferred_remote_events`, the pull cursor, `product_tax`, `fiscal_receipts` and `tag_prints.`

Consequences on a synced shop:
- Unsynced events are destroyed without warning.
- The server keeps everything.
- The next catalog merge re-adds all products with stock 0, because stock events are not replayed (cursor kept and ids known).
- Fiscal rows are orphaned.

`seed_demo.flag` in the data folder triggers `seed_demo_shop`, which calls this reset on next start, with no confirmation. Demo outbox rows are marked synced (demo_seed.rs:298), so fake sales do not reach the cloud, but the real local data is gone.

Fix (S): refuse reset while `pending_outbox_count > 0` unless forced. Clear the cursor and applied ids with the data, or warn that the server still has the history. Ignore `seed_demo.flag` when `shop_activated` or a shop token is set.

### 12. P2: pull blocked by an unexpected error (worker.rs:573-577)

`apply_remote_event` converts only `Validation` and `ConstraintViolation` to "Malformed, skip". Any other `Err` (SQLite full/IO, `NotFound`, `Serde`, `Lock`) returns from `pull_remote_events` and retries the same event every tick. Disk-full is truly transient, but a deterministic error in one event (for example a `NotFound` raised inside an apply helper) blocks the cursor permanently. The only trace is a `warn!`; there is no counter, no crash-log entry and no skip.

Fix (S): count consecutive failures per `event_id`. After about 10, record a WARN crash log, park the event in `deferred_remote_events` or a `pull_failed` table, and advance. Show it in diagnostics.

### 13. P2: limit 2000 and seed loop (worker.rs:371-436)

- `GET /products?limit=2000` and `search_products(..., 2000)` cap the merge and the first-time seed. A catalog above 2000 never converges through this path.
- When the server returns an empty list (a new shop, or a fault returning `[]`), the worker pushes `seed-<device>-<pid>` for every local product on every cycle. A server-side rejection would repeat it every 8 s for up to 2000 events.

Fix (S): page the snapshot, mark the seed done in `settings` after one success, and cap seed batches.

### 14. P2: balance clamp (remote.rs:940)

`new_debt = if payment { (old_debt - amount).max(0) }`. If a payment event is applied before its debt event (two kassas, different outbox timing), the payment is lost against a zero balance. The server sums signed deltas without clamping (documented), so the kassa and the server end with different balances for the same ledger. The same applies to the clamp in the local payment path.

Fix (S): never clamp. Store the signed ledger sum and display `max(0)` only. Or recompute `debt_uzs` as `SUM(delta)` from the ledger.

### 15. P2: clock skew and timestamp formats

- Product and staff last-writer-wins uses each device's wall clock (`newer(...)`). A kassa with its clock hours ahead wins every conflict for that period, and a bad edit may stay. Phone edits through LAN are re-stamped with the desktop clock (good), but kassa to kassa edits are not.
- Local timestamps are `Utc::now().to_rfc3339()` (`+00:00`, microseconds), so string range compares are consistent for local rows. Remote rows keep the sender's string (`Z`, `+05:00`, no zone). Range queries (`created_at >= start_utc`) and the anchor then mis-order by up to 5 h, and `Z` sorts after `+00:00` within the same second.
- The Tashkent day boundary is handled correctly in `tashkent_day_utc_bounds`.

Fix (S/M): normalize every stored timestamp to UTC RFC3339 on write (parse, then `with_timezone(Utc)`), and reject or clamp future dates (see 4). A Lamport-style `rev` or a server-assigned version would fix LWW for good.

### 16. P2: migrations without a version

`migrations.sql` is `CREATE ... IF NOT EXISTS`, then `migrate_product_search` runs idempotent `ALTER ... ADD COLUMN` guarded by `PRAGMA table_info`, all in one transaction (good: a crash cannot leave a half-migrated FTS). Limits:

- No `user_version`. Changing a CHECK, column type or FK is impossible. Downgrading the app after an upgrade is untested.
- A backfill `UPDATE` with a long scan runs on the UI thread at start-up.
- `Database::open` failure makes the app return silently (main.rs:77-90) after logging. A locked or corrupt DB means a dead kassa until someone replaces the file by hand. `check_integrity` only logs.

Fix (M): add `PRAGMA user_version` with numbered migrations. Take a `VACUUM INTO` copy before migrating. On open failure, offer "restore latest backup" instead of exiting.

### 17. P2: unbounded growth

- `sync_outbox status='failed'`: never deleted (finding 1).
- `crash_logs status='pending'`: when offline, every WARN writes a row. `record_warn` is called per bad pull event and per cursor reset. There is no cap, and only 25 are shipped per cycle.
- `applied_remote_events`: one row per event ever applied, by design (needed for replay). Keep it, but bound it with a "compact below cursor N" approach once the cursor-reset window is closed.
- `prune_synced_queues` runs only in `Database::open`. A kassa left on for weeks never prunes.
- Indexes look adequate: `sync_outbox(status, created_at)`, `idx_sales_created_at`, `sale_items(sale_id)`. `stock_writeoffs` has no `created_at` index, which is minor.
- FTS drift is detected only by a row count at start-up (`ensure_fts5_healthy`). The triggers keep it consistent day to day. A same-count drift would not be caught, but is unlikely.

Fix (S): cap `crash_logs` at about 5k rows, prune on the Z-close path as well, and show the failed-outbox count.

### 18-20. P3

- **18:** order by `rowid` instead of `created_at` in `fetch_pending_outbox`.
- **19:** prefer the id match when both match, or reject ambiguity.
- **20:** run a one-off `VACUUM` once on existing DBs if incremental vacuum is expected to work.

## Answers to the brief's questions

- **Lost event?**
  - Locally no: the transaction is atomic.
  - To the server, yes: `failed` parking (1) and power-cut durability (3).
  - Remote to local: `Malformed` is skipped and logged. `Deferred` events wait up to 30 days for the product. After that they are dropped with a WARN (remote.rs:207).
- **Duplicated?** No, as long as the id table is intact (not after a restore or clone, finding 5). The LAN and pull paths share `applied_remote_events`.
- **Out of order?** Deltas commute. Product and staff LWW depends on wall clocks (15). Ledger clamps do not commute (14).
- **Two kassas oversell or diverge?** Oversell is possible and allowed by design. Divergence happens through findings 5, 9 and 14.
- **Crash mid-transaction?** SQLite rolls back. The sale, stock and outbox row are atomic. The power-cut case is finding 3.
- **Failed push?** Network errors and 5xx keep the queue intact. 4xx parks events (1). One poison 5xx blocks (2).
- **Migration safety?** Additive only and idempotent, but unversioned and no recovery (16).
- **Clock skew?** Findings 4 and 15.
- **Money math?** The code uses `saturating_*` throughout and `line_amount` for weighed rounding (round half away). I found no overflow path in the files read. i64 totals are safe at this scale.
- **SQL injection?** No. All user values are parameters. `format!` into SQL uses constants only (`PRODUCT_SELECT_COLS`, table and column names in data_anchor, the escaped backup path). FTS terms strip `"` and `*` and are quoted.
- **Secrets in DB?** Tokens and the PIN hash sit in `settings` in plain text. They are copied into backups and, for staff, into cloud events (6, 10).

## Solid parts (do not touch)

- Outbox written in the same transaction as the effect, with `INSERT OR IGNORE` by event id (`enqueue_outbox_as`).
- `apply_remote_event`: duplicate check, savepoint per event, applied id and cursor in one commit. Malformed events never block the cursor (validation and constraint errors are caught).
- Cursor can only move forward (`set_cursor_max`) and resets safely when the server log is reset (`latest_seq`), backed by `applied_remote_events` never being pruned.
- Deferred events for unknown products (30-day retry), with partial-sale deferral of only the unknown items.
- Stock deltas never overwrite `stock_qty`. `product_upsert` and `merge_catalog_snapshot` zero the incoming stock when pull is on.
- Weighed and measured units: stored as integer thousandths, unit locked once stock or history exists.
- Checkout transaction: unit-cost snapshot, DataMatrix uniqueness inside the transaction, aggregate stock demand per product, saturating money math.
- PIN: salted PBKDF2 with a persisted lockout, constant-time compare, plaintext migration with secure_delete.
- FTS rebuild inside the migration transaction; WAL, busy_timeout and journal_size_limit set sensibly.
- Poison-event isolation and the `rejected_ids` contract for malformed 200 replies. A 200 with an unexpected body is not treated as success.
- Licence: Ed25519-signed tokens, state evaluated offline, clock guard with tolerance, mirror copies. The weakness is only the inputs (finding 4).
- LAN server: body cap, per-IP auth-failure throttle, connection semaphore, request deadline.

## Suggested fix order

1. Finding 1 (4xx classification plus retry/visibility of `failed`), and finding 2. This closes the permanent data-loss path. Effort S/M.
2. Finding 4 (clamp remote timestamps, exclude remote rows from the anchor) and finding 3 (FULL synchronous). Both are small. They stop remote lockouts and power-cut losses.
3. Finding 6 (stop syncing PIN hashes, lock down the owner row). Effort M. Decide the staff model first.
4. Finding 5 (device_id tied to machine, real restore function with own-event replay). Effort M.
5. Finding 7 (owner override for stock 0) and finding 9 (sold_markings from remote sales). Effort S.
6. Findings 10, 11, 16 (backup off the UI thread with a second destination, safe reset, `user_version` with a pre-migration backup).
7. Findings 12-15, 17 as a robustness pass (pull-failure counter, paging, no clamps, normalized timestamps, caps).
