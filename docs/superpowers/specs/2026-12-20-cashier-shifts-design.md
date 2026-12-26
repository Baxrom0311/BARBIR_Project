# Cashier shifts, staff PINs and owner handover: shared contract (desktop, backend, mobile)

Status: approved by the shop owner in conversation on 2026-12-19/20. Desktop part is done by the main session; this file is the contract the backend and the mobile app implement against.

## Rules (already decided)

* Every cashier signs in with a personal 4-digit PIN (unique across active staff). The PIN identifies the person.
* Owner (`egasi`) and warehouse clerk (`omborchi`) go straight to Ombor, they never sell. Cashiers (`kassir`) sell.
* Each cashier has at most one OPEN shift; all sales, refunds, nasiya cash, cash operations land in that shift.
* A shift is "forgotten" when open >= 14 hours or opened on an earlier Tashkent calendar day.
* Anybody may close a forgotten shift of someone else: `close_kind = by_other`, `counted = false`, `actual_cash = expected_cash`, `cash_diff = 0`, `closed_by = closer name`. The owner closing it is `close_kind = forced`. The owner of the shift closing it is `normal` and must give a counted amount.
* A closed shift has `handover_status = pending` until the owner takes the cash over (`accepted`, with `handover_cash`, `handover_at`, `handover_by`). Accepted shifts never change again. Legacy shifts have `handover_status = none`.
* Cash can also move without a sale: `cash_ops` (`out`, `in`, `transfer_out`, `transfer_in`), they change `expected_cash`.
* No Telegram. The owner sees shifts in the desktop Ombor and in the mobile app.

## Sync events (desktop -> server through `/api/v1/sync/push`; the server keeps every event verbatim in `sync_log`, other kassas pull them)

All payload fields are snake_case JSON. Money is integer so'm.

### `staff_upsert` (entity_id = staff id)
```json
{"id":"owner","full_name":"baxrom","role":"egasi|omborchi|kassir","pin_hash":"pbkdf2-sha256$100000$<salt>$<hash>","active":true,"updated_at":"RFC3339"}
```
Last writer wins by `updated_at`. Stored in table `staff(shop_id,id,full_name,role,pin_hash,active,updated_at)`. Other kassas PULL it and apply it (desktop does that). `pin_hash` must NEVER appear in any HTTP API response.

### `shift_open` (entity_id = shift id)
The `Shift` object below with `status:"open"`. Server upserts the `shifts` row; if a row for that id already exists (closed arrived first) it must not be reopened.

### `shift_close` (entity_id = shift id), extended
Same `Shift` object with `status:"closed"` and the new fields. The server currently does `ON CONFLICT DO NOTHING`; it must now UPDATE the row to the closed state when the stored row is still open (and insert when missing). A later duplicate is ignored.

`Shift` JSON (desktop `Shift` struct; new fields marked *new*; unknown/missing new fields on old clients default as shown):
```json
{"id":"...","shift_number":129,"cashier_name":"Dilnoza","opened_at":"RFC3339","closed_at":"RFC3339|null",
 "opening_cash":500000,"expected_cash":3464000,"actual_cash":3454000,"cash_diff":-10000,
 "total_cash_sales":0,"total_card_sales":0,"total_debt_sales":0,"total_refunds":0,"total_sales_count":0,"net_profit":0,
 "status":"open|closed","kassa_no":1,
 "staff_id":"","closed_by":"","close_kind":"normal|by_other|forced","counted":true,
 "handover_status":"none|pending|accepted","handover_cash":null}
```
*new*: `staff_id`, `closed_by`, `close_kind`, `counted`, `handover_status`, `handover_cash`. Defaults for old clients: `staff_id:""`, `closed_by:""`, `close_kind:"normal"`, `counted:true`, `handover_status:"none"`, `handover_cash:null`.

### `cash_op` (entity_id = op id)
```json
{"id":"...","shift_id":"...","kind":"out|in|transfer_out|transfer_in","amount_uzs":25000,"reason":"Inkassatsiya","note":"","counterpart_shift_id":null,"created_by":"Dilnoza","created_at":"RFC3339"}
```
Idempotent insert into `cash_ops(shop_id,id,...)`.

### `handover_accept` (entity_id = shift id)
```json
{"shift_id":"...","received_cash":3454000,"accepted_by":"baxrom","accepted_at":"RFC3339","source":"desktop|mobile"}
```
Server: set `handover_status='accepted'`, `handover_cash`, `handover_at`, `handover_by` on the shift if it is closed and still `pending` (otherwise ignore). Kassas pull it and apply it to their local shift row. When the owner accepts in the MOBILE app, the server itself appends this event (source `mobile`) to `sync_log` so every kassa receives it.

## HTTP API for the mobile app (owner only; same auth as the existing analytics endpoints)

* `GET /api/v1/shifts?status=open|closed|pending|forgotten|attention&cashier=<name>&kassa_no=<n>&from=<RFC3339>&to=<RFC3339>&limit=50&cursor=<opaque>`
  -> `{"shifts":[ShiftView...],"next_cursor":"..."|null}` newest first (by shift_number desc within shop, then opened_at).
* `GET /api/v1/shifts/summary` -> `{"pending_handover":n,"forgotten_open":n,"big_diff":n,"uncounted":n,"big_diff_threshold":10000}`
  * `big_diff` = closed shifts in the last 14 days with `abs(cash_diff) >= threshold`; `uncounted` = closed shifts with `counted=false` and `handover_status<>'accepted'`.
* `GET /api/v1/shifts/{id}` -> `ShiftView` plus `"cash_ops":[CashOp...]`.
* `POST /api/v1/shifts/{id}/accept` body `{"received_cash":3454000}` -> updated `ShiftView`. 409 when the shift is not closed+pending. 400 for negative amounts.

`ShiftView` = the `Shift` JSON above plus: `kassa_no`, `handover_at`, `handover_by`, `is_forgotten` (open and >=14h or opened on an earlier Tashkent day), `attention` (array of any of `pending_handover`, `forgotten`, `big_diff`, `uncounted`). `net_profit` is included (owner endpoint).

Money fields are integers; times are RFC3339 UTC; the app renders Tashkent time.

## Server schema (migration 013, embedded, idempotent, guarded like 012)
* `staff`, `cash_ops` tables (all rows scoped by `shop_id`, primary key `(shop_id,id)`).
* `shifts`: add `staff_id text`, `closed_by text`, `close_kind text default 'normal'`, `counted boolean default true`, `handover_status text default 'none'`, `handover_cash bigint`, `handover_at text/timestamptz`, `handover_by text`, `shift_id`-based lookups indexed. Existing rows keep defaults.
* Backups/snapshots/restore (`tenantbackup`, snapshot code) must include the new tables.

## Desktop obligations (main session)
Emit `staff_upsert`, `shift_open`, extended `shift_close`, `cash_op`, `handover_accept`; apply pulled `staff_upsert` and `handover_accept`; ignore the others from other kassas.
