# Sync protocol v2 (multi-shop, multi-kassa)

Source of truth for the shop: **PostgreSQL on the server** (every row has `shop_id`).
Each kassa keeps a local **SQLite** copy and an outbox, so selling never needs internet.

## Identity and auth
- A shop = one license (opaque shop id `lic-<hex(HMAC(secret,key))[:32]>`, so a token never reveals the license key; trial: `trial-<server trial id>`). A trial token is only issued on an EXACT fingerprint match with the stored trial. `shop_id` and `sync_token` come back from
  `/api/v1/license/{trial,activate,refresh}`.
- Every sync call sends `Authorization: Bearer <sync_token>` and `X-Device-ID: <device id>`.
  The token is either a per-device session token `bd1.*` (revocable, preferred) or the legacy stateless `bz1.*`; a revoked session answers `401 session_revoked`, a revoked/blocked shop `403 shop_revoked` (see `API.md`, "Sessions and tokens"). Push is limited to 120 requests/min per shop (`429`, honour `Retry-After`).
  The legacy global `SYNC_TOKEN` maps to shop `default`.
- Shop context fails closed. The server never falls back to `default` when a request or job carries no shop:
  every shop-scoped store call without one is refused (`ErrShopContextMissing`, nothing is read or written), a
  token that resolves to no shop answers `401 {"error":"shop_context_missing"}`, a handler that reaches the store
  without a shop answers `500 {"error":"shop_context_missing"}`. The original shop keeps working because the
  global `SYNC_TOKEN` is resolved **explicitly** to `default` in `resolveToken`; the localhost-only `/pair` page also
  names `default` explicitly. The Telegram bot (commands, alerts, digest) and heartbeat alerts run scoped to
  `TELEGRAM_SHOP_ID` (default `default`). JSON-file mode (no `DATABASE_URL`) stays a single-shop store that ignores
  the shop id.
- Every PostgreSQL call made by the store has a client deadline (`DB_QUERY_TIMEOUT`, Go duration, default `10s`,
  `0` disables) and every pooled session a server-side `statement_timeout` (`DB_STATEMENT_TIMEOUT`, default `30s`,
  `0` disables) and `idle_in_transaction_session_timeout = 60s`. Migrations and tenant restores lift both for their
  own session / transaction. A `statement_timeout` in `DATABASE_URL` wins over the default.
- Phones get the shop's `sync_url` + `sync_token` by scanning the QR shown by the desktop
  (`baribiz://pair?url=&token=&store=`, see existing pairing code); the token must be the shop token, not the legacy one.

## Push (exists): `POST /api/v1/sync/push`
Body `{device_id, events:[{id, event_type, entity_id, payload, created_at}]}`.
Reply `{accepted_ids:[...], processed:n, data_epoch:"..."}`. Only ids in `accepted_ids` are synced; anything else is retried.
`data_epoch` is explained in "Server restore: data epoch" below.
Event ids are globally unique and are the idempotency key everywhere (desktop UUID v7; phones use `ev-<prefix>-<base36>-<rand>`; any opaque string is accepted).

Event types: `product_upsert`, `stock_intake`, `sale`, `shift_open`, `shift_close`, `writeoff`,
`inventory_audit`, `stock_adjust`, `customer_debt_tx`, `supplier_tx`, `staff_upsert`, `cash_op`, `handover_accept`,
`cafe_features` (see "Cafe / fast-food"), `cafe_config` (see "Cafe configuration"), `cafe_kitchen_status` (see "Cafe analytics links"),
`cafe_delivery_status` (see "Cafe delivery status"), `loyalty_entry` (see "Cafe loyalty"), `cafe_prep_time` (see "Cafe kitchen preparation times"),
`cart_removal`, `product_variant_upsert`, `discount_rule_upsert` (see "Clothing modules")
(authoritative list: the `switch` in `processEvent`, `backend/internal/db/store.go`). A server that meets an event type it does
not know accepts it, keeps it verbatim in `sync_log` (relayed to the other devices) and projects nothing, so a newer kassa can talk
to an older server without losing events. (`cafe_features`, `cafe_config`, `cafe_kitchen_status`, `cafe_delivery_status`, `loyalty_entry` and `cafe_prep_time` are KNOWN types: a malformed one is still rejected.)

## Pull (new): `GET /api/v1/sync/pull?cursor=<int64>&limit=<1..500>`
- Server appends every accepted event (all types, raw payload) to `sync_log`
  (`shop_id`, `seq BIGSERIAL` per table, `device_id`, `event_id`, `event_type`, `entity_id`,
  `payload JSONB`, `created_at`, `received_at`). Re-pushing an already logged `(shop_id, event_id)` does not add a second row.
- Reply `{events:[{seq, event_id, device_id, event_type, entity_id, payload, created_at}], next_cursor, more}`.
  Events are ordered by `seq`, only `seq > cursor`, and **never include the caller's own device_id**.
  `cursor=0` replays the shop's whole history (new kassa bootstrap). `next_cursor` is the highest `seq`
  returned (or the input cursor when empty). `more=true` means call again immediately.
- Pull is read-only and cheap; clients poll every 10 s with the push loop.
- `include_self=1` (or `true`, optional, added later): the caller's own events are returned too. Used to restore a reinstalled
  kassa that kept its device id (otherwise its own history would never come back). Default behaviour is unchanged; an older
  server ignores the parameter.

## Devices: `GET /api/v1/devices`
Returns `{"devices":[{device_id,kassa_no,app_version,first_seen,last_seen}]}`. Clients send `X-Device-ID` (required on pull),
optional `X-Kassa-No` and `X-App-Version`. At most 20 device ids per shop (409 `too_many_devices`).
Each device entry also carries `heartbeat` (`last_seen`, `version`, `pending`, `failed`, `last_backup_at`, `quick_check_ok`,
`kassa_no`) once the kassa sent one.

### Heartbeat and kassa number (additive, PostgreSQL only)
- `POST /api/v1/heartbeat` `{version, pending, failed, last_backup_at, quick_check_ok, kassa_no}` with `X-Device-ID`: stored per
  device in `device_heartbeats` (migration 017). Clients send it about every 5 minutes; failures are ignored (old servers answer
  404, a local-store server 501). `HEARTBEAT_ALERTS=true` turns on Telegram alerts (silent > 30 min in working hours,
  `failed > 0`, `quick_check_ok = false`; once an hour per device).
- `POST /api/v1/devices/kassa-no` `{preferred?}` -> `{kassa_no, conflict, suggested?}`: the device's number, or the lowest free
  positive one. A preferred number is never refused; `conflict:true` + `suggested` is only a warning. Idempotent.
- `GET /api/v1/reports/today`: exact day figures (see `backend/api/openapi.yaml`).
Products also carry `sku` (string) and `is_weighed` (bool); omitted in a payload = keep the stored value.

## Optional fields added with units / expiry / cashier shifts (all backwards compatible)
Old clients simply omit them; the server never requires them and never drops them.
- `product_upsert`: `unit` (`dona|kg|litr|metr`). Omitted (and no `is_weighed`) = keep the stored unit; `is_weighed = true`
  without a unit = `kg`; a measured unit always implies `is_weighed = true`. Stored in `products.unit` (migration 014, backfill:
  weighed -> `kg`, else `dona`) and returned by `GET /api/v1/products` and the `products` snapshot section.
  Quantities of measured units are plain integer thousandths (g, ml, mm): the server applies them exactly like grams.
- `stock_intake`: `expiry_date` (`YYYY-MM-DD`, absent/empty = none), stored in `stock_intakes.expiry_date`.
  `GET /api/v1/products` returns `expiry_date` (latest dated delivery of the product, else `null`) and `expiry_days`
  (whole days from today in Asia/Tashkent, negative = expired, else `null`). Both are read only.
- `shift_open` / `shift_close`: `kassa_no` is the kassa the shift ran on; `cash_diff_reason` (string, default empty) is stored in
  `shifts.cash_diff_reason` and returned by the owner shift endpoints (`ShiftView`) and the `shifts` snapshot section.
- `staff_upsert`: `phone` (string) and `max_discount_pct` (integer 0..100, clamped by the server), stored in `staff`. `pin_hash` is
  never returned over HTTP.
- `staff_upsert` trust rules on a kassa that RECEIVES the event (anyone holding the shop sync token, e.g. a paired phone, can send
  events, so the receiver does not trust them blindly):
  - The owner row (`id = "owner"`, role `egasi`): a kassa that already has an owner PIN NEVER replaces it from a remote event
    (the sent `pin_hash` is ignored), and a remote event never deactivates the owner. A kassa without an owner PIN yet (a new
    kassa joining the shop) takes the first owner hash once, so it can be set up. The owner changes the PIN on each kassa himself.
  - The role `egasi` exists only on the owner row: an event with role `egasi` for another id, or another role for the owner id,
    is ignored (no second owner, no promotion over sync).
  - `pin_hash` of cashiers/warehouse staff is still sent and accepted (a cashier must be able to sign in on every kassa). The
    hash is PBKDF2 over a 4 digit PIN, so it is only as secret as the sync channel: treat the shop token as full trust.
    Open point: signing staff events with an owner key would stop a token holder from changing a cashier PIN.
  - A cashier row that arrives without `max_discount_pct` starts at the cashier default (5%), not "no limit".
- `sale` (refund rows): optional `approved_by` (string): the owner who approved the refund. Absent on sales and on old senders.
- DataMatrix codes: every kassa that applies a `sale` event writes the `marking_code` of its items into the local table
  `remote_markings` (no foreign keys), so the same code cannot be sold again on another kassa. A refund event removes it.
  A code that is already known as sold (another kassa sold it first) does not reject the event: stock still moves and the
  clash is returned as a warning (WARN crash-log entry). `sold_markings` itself is still not synced.
- Backups (`tenantbackup`) copy whole rows, so the new columns are included; importing an older export fills the defaults above.

## Cafe / fast-food (migration 017, all backwards compatible)
Design: `docs/superpowers/specs/2026-12-26-cafe-fastfood-v2-design.md`. A plain shop sends none of this and nothing changes.
- `product_upsert`: optional `track_stock` (bool). Absent = `true` for a new product, keep the stored value on an update.
  A product is a **stockless dish** only when `track_stock = false` AND the shop's stored `cafe_features` profile has
  `business_type` fastfood|cafe AND `sell_without_stock = true` (desktop `cafe_stockless_enabled`). A stockless dish: sales and
  refunds never move its stock on the server, it is never reported as low stock (`/kam`, alerts). In any other shop (no profile,
  `business_type = shop`, or the switch off) `track_stock = false` has NO effect: every product moves stock and can be low, so a
  shop that tried cafe mode and went back does not drift from its kassas. The profile is read per event, so a `cafe_features`
  earlier in the same push already counts. Kassas applying a remote `sale` must use the same rule. Stored in `products.track_stock`.
  Changing `track_stock` is master data (newer `updated_at` wins, like every other product field). Stock effects parked for a
  product the server did not know yet (out-of-order sync, migration 015) are DISCARDED when that product arrives as a stockless
  dish, so a dish never gets stock.
- `sale`: optional `cafe` object (desktop `CafeOrderRecord`, snake_case):
  ```json
  "cafe": {"id": "<uuid v7>", "sale_id": "<sale id>", "order_no": 27, "order_day": "2026-12-26",
           "order_type": "dine_in|takeaway|delivery", "table_label": "", "note": "",
           "service_charge_uzs": 5000, "kitchen_status": "printed", "created_at": "...",
           "lines": [{"product_id": "...", "name": "Lavash", "qty": 2, "note": "piyozsiz", "to_kitchen": true}]}
  ```
  Stored in `cafe_orders` + `cafe_order_lines` in the SAME transaction as the sale (`ON CONFLICT DO NOTHING`; a replayed
  sale never writes a second order). Validation (failure rejects the whole sale event -> `rejected_ids`): `id` required,
  `order_no > 0`, `order_type` in `dine_in|takeaway|delivery`, `service_charge_uzs >= 0`, `sale_id` empty or equal to the
  sale id, `order_day` empty (derived from `created_at` in Asia/Tashkent) or `YYYY-MM-DD`, text fields <= 500 bytes,
  <= 500 lines. `service_charge_uzs` is already part of the sale `total_uzs`. `"cafe": null` equals absent.
- `sale` -> `cafe.delivery` (optional, migration 025, delivery orders of the `delivery` module only; absent everywhere else
  and from older kassas): `{"phone": "+998 90 123 45 67", "address": "...", "landmark": "", "note": "", "fee_uzs": 10000,
  "payment": "paid|cod"}`. `fee_uzs` (>= 0, negative rejects the sale) is already part of the sale `total_uzs` (like the
  service charge). Stored as `cafe_orders.delivery` (JSONB) + `cafe_orders.delivery_fee_uzs`; dropped when `order_type`
  is not `delivery`; unknown `payment` = `paid`; texts clipped to 500 characters. Returned by the restore snapshot.
  The status / courier (Tayyorlanmoqda / Yo'lda / Yetkazildi / Bekor) follows as `cafe_delivery_status` (see "Cafe delivery
  status"); a cancelled delivery is still a refund (normal `sale` refund row with `refund_of_sale_id`) plus its
  `cancelled` status event. Spec: `docs/superpowers/specs/2026-12-27-cafe-delivery.md`.
- `cafe_features`: payload = the desktop `CafeFeatures` JSON object (`business_type` `shop|fastfood|cafe` + module switches).
  Stored per shop in `shop_features` (last pushed wins, `updated_at` = event `created_at`), always logged for pull, also
  readable/writable over `GET/PUT /api/v1/shop/features`. Not an object or an unknown `business_type` -> rejected.
  Kassas that do not know the type ignore it on pull.

## Cafe analytics links (migration 021, all backwards compatible)
Two facts the cafe analytics (`GET /api/v1/cafe/stats`) need and the original payloads did not carry. A plain shop sale
payload is unchanged.
- `sale` (refund rows): optional `refund_of_sale_id` (string): the sale this refund reverses (desktop `sales.refund_of_sale_id`).
  The desktop sends it only on refunds of CAFE sales (shop refund payloads stay byte-identical). Stored in
  `sales.refund_of_sale_id` ('' = unknown); dropped on a non-refund sale or when equal to the sale's own id. The stats
  leave out an order whose linked refunds cover its total and subtract a partial refund (money, profit, dish quantities).
  Refunds without the link (older kassas) cannot be matched: their order still counts. The Telegram cafe summaries
  (today / per shift, `/kafe [bugun|kecha|hafta]`, `/taom <nomi>`, the cafe part of `/kunlik`) net refunds by the
  same rules; `/kafe` counts linked refunds and fully refunded orders on their order's day. `GET /restore/snapshot?section=sales` returns the link on linked
  refunds (key absent otherwise).
- `cafe_kitchen_status`: `{"order_id": "...", "sale_id": "...", "kitchen_status": "pending|printed|failed|skipped",
  "updated_at": "<RFC 3339>"}`, entity id = order id. The kassa prints the kitchen ticket AFTER the sale (with
  `cafe.kitchen_status = "pending"`) is queued, so the print result (and every later reprint) follows as this event, queued
  in the same SQLite transaction that updates `cafe_orders.kitchen_status`. Server: last writer wins per order by
  `updated_at` (`cafe_orders.kitchen_status_at`); an unknown order (sale rejected / not pushed) or a stale status is
  accepted, changes nothing and is not relayed. Kassas ignore the type on pull. Malformed (no order id, unknown status, bad
  timestamp) -> rejected.

## Cafe delivery status (migration 027, all backwards compatible)
Own-courier deliveries (module `delivery`, spec `docs/superpowers/specs/2026-12-27-cafe-delivery.md`). The order itself
travels in its `sale` (`cafe.delivery`, status implicitly `cooking`); every later change is one event:
- `cafe_delivery_status`: `{"sale_id": "...", "order_id": "...", "status": "on_way|delivered|cancelled", "courier": "Ali",
  "updated_at": "<RFC 3339>"}`, entity id = sale id, idempotent by event id. Queued in the SAME SQLite transaction as the
  change: "Yo'lda" (courier picked / reassigned), "Yetkazildi" (the courier came back, COD cash handed over), and the refund
  of a delivery order (`cancelled`, courier kept). A local change is stamped `max(now, row version + 1 ms)`.
- **Merge rule** (server `models.DeliveryStatusWins` = desktop `delivery::status_wins`), independent of arrival order:
  rank `cancelled` > `delivered` > `on_way` > cooking (no event yet) wins regardless of the stamps (`cancelled` is final,
  `delivered` beats any open status even with an older stamp); within the same status the newer `updated_at` wins, an equal
  stamp goes to the greater courier string, and a fully equal version applies again (idempotent). So every kassa and the
  server converge whatever order the events arrive in, and a "Yo'lda" from a kassa with a skewed clock can never reopen a
  delivered / cancelled order.
- Server: validation (failure -> `rejected_ids`): `sale_id` 1..100 characters, `status` in the list (`cooking` is never sent),
  `updated_at` RFC 3339, courier clipped to 500 characters. Applied to the delivery order of that sale:
  `cafe_orders.delivery_status`, `delivery_courier` (an empty courier keeps the stored one), `delivery_status_at`,
  `delivered_at` (set when it becomes delivered, kept by a later cancel). An unknown order, a non-delivery order or a losing
  status is accepted, changes nothing and is NOT relayed. The JSON store keeps the same fields inside the stored sale's
  `cafe` object (server side only: `Normalize` clears them from a sale payload). Telegram `/kuryer` and the `/kafe` courier
  line read them ("" = no event yet = cooking).
- Kassa applying a pulled `cafe_delivery_status`: updates its own `cafe_deliveries` row (when it sold the order) or its
  mirror `cafe_remote_deliveries` (filled from the other kassa's pulled `sale` with `cafe.delivery`, so the order shows in its
  "Yetkazmalar" list and any kassa can send the courier / mark it delivered; "Bekor" = refund stays on the selling kassa).
  Same merge rule; never re-queued. Unknown delivery = `Ignored`; malformed = WARN entry, cursor moves on.
- **Deploy order: server first.** An OLD server does not know the type and takes the forward-compatible default (accepted,
  stored verbatim, relayed unprojected), so nothing is parked as failed; it only cannot show courier money in Telegram.
  Older kassas ignore the type on pull (unknown type = `Ignored`), and they do not mirror other kassas' deliveries.

## Cafe configuration (migration 018, all backwards compatible)
Menu tiles, modifier groups, dish <-> group links, recipes (texnik karta) and the table map are backed up to the server and
replicated to every kassa of the shop, so a dead kassa can be rebuilt and a second kassa gets the same setup. Open (unpaid)
table orders are NOT part of it (they stay on their kassa). Desktop: `desktop/src/cafe/config_sync.rs`.
- One event type `cafe_config`, payload = one entity with its FULL current state:
  ```json
  {"kind": "menu_item|modifier_group|dish_modifiers|recipe|table|stop|combo|qr_menu|courier", "key": "<id>",
   "data": {...} | null, "updated_at": "2026-12-26T10:00:00.123+00:00"}
  ```
  `data = null` = deleted. Keys and `data` shapes (snake_case, ids are the shared product / group / table ids):
  | kind | key | data |
  |---|---|---|
  | `menu_item` | product id | `{product_id, sort_order, tile_color ("" or #RRGGBB), is_visible, send_to_kitchen}`; null = no row (menu defaults) |
  | `modifier_group` | group id | `{id, name, min_select, max_select, sort_order, is_active, options: [{product_id, sort_order}]}`; null = group deleted (its options and dish links go with it) |
  | `dish_modifiers` | dish product id | `{product_id, group_ids: [...]}` in popup order (empty = none) |
  | `recipe` | dish product id | `{product_id, lines: [{ingredient_id, qty_base}]}`; null = no recipe |
  | `table` | table id | `{id, label, zone, seats, sort_order, is_active}`; a removed table is sent with `is_active: false` (tables are never hard-deleted; null also just hides it) |
  | `stop` | dish product id | `{product_id, stop_day ("YYYY-MM-DD", Tashkent day of the stop), stopped_at, stopped_by}`; null = not stopped (stop-list "TUGADI"). Kassas count a stop only on its `stop_day` unless the owner keeps stops overnight; the automatic "xomashyo tugadi" stop is computed locally and never sent |
  | `combo` | combo product id | `{product_id, slots: [{name, qty, default_product_id, swaps: [{product_id, surcharge}]}]}` (slot number = position); null = no longer a combo. Deferred while the combo or a component product is unknown |
  | `qr_menu` | always `menu` | `{token, title}`: the public QR menu (`GET /menu/{token}`, docs/superpowers/specs/2026-12-27-cafe-qr-menu.md). `token` = 22..64 of `A-Z a-z 0-9 _ -`, `title` <= 100 characters; any other key is rejected. A token another shop already holds is rejected (unique across shops). The page is shown only while the shop profile is fastfood/cafe with `qr_menu: true`. Optional `rotated_at` (RFC 3339, when the token was made): **not plain LWW** — the server and every kassa keep the token with the newest `rotated_at` (missing = oldest, tie = larger token) whatever the event's `updated_at`, while `title` stays last writer wins by `updated_at`; so a kassa that pushes a title change with a stale token never undoes another kassa's "Yangi havola". The per-table refs of table QR cards (`?t=`) derive from the token (spec 2026-12-27-cafe-qr-call.md) |
  | `courier` | lowercased trimmed courier name | `{name, sort_order}`: one delivery courier of the shop (module `delivery`); null = removed. Only the list syncs (the default fee and the fee MXIK code stay per kassa). Never deferred. Server: `name` must be a non-empty string. A kassa's courier list made before this kind existed is sent with its next courier add / remove. **Server first**: an old server REJECTS an unknown kind (`rejected_ids`, the kassa parks the event), and an old kassa reports it as malformed on pull (one WARN entry per event, skipped and recorded as applied: after upgrading, that kassa gets the courier only with the next edit of it) |
  A change that touches several entities queues one event per entity in the same SQLite transaction (saving a modifier group
  also sends `menu_item` for its options, which get hidden from the menu; deleting a group also sends the new `dish_modifiers`
  of every dish that used it; moving a tile sends `menu_item` for every tile of that category).
- **Last writer wins per (shop, kind, key) by `updated_at`**, the same on the server and on every kassa. Equal timestamps: the
  later arrival applies. A kassa stamps a local edit with `max(now, stored version + 1 ms)`, so its own edit always beats what it
  has already seen even when its clock is behind. A clock far in the FUTURE wins until a later edit (no clamping: clamping would
  make the kassas disagree with the server).
- Server: validation (failure -> `rejected_ids`): `kind` in the whitelist, `key` 1..100 characters after trim, `updated_at`
  RFC 3339, `data` present and a JSON object of at most 64 KiB, or null. Stored in `cafe_config(shop_id, kind, key, data JSONB
  NULL, updated_at TIMESTAMPTZ)`; a deletion is kept as a tombstone (`data` NULL) so a stale create can never resurrect it. An
  event older than the stored row is accepted but changes nothing and is NOT relayed. Included in the daily tenant backup and in
  the `cafe_config` restore snapshot section. The single-shop JSON store keeps the same rows (`cafe_config` map) with the same rule.
- Kassa applying a pulled `cafe_config`: writes the local cafe tables directly (never re-queued: no echo) and records the version
  in `cafe_config_versions(kind, key, updated_at)`; an older event is `Ignored`. An event that refers to a product (or a modifier
  group, for `dish_modifiers`) the kassa does not know yet is **deferred** like a stock event of an unknown product: every
  reference is checked before the first write (no partial state), the payload waits in `deferred_remote_events` and is retried
  after the next product update and at the start of every pull cycle; after 30 days it is dropped with a WARN entry (the next
  edit of that entity sends it again). An invalid payload is reported as malformed (WARN entry, cursor moves on). Own-event
  recovery (restore from a backup) re-applies an own `cafe_config` when the kassa holds no or an older version of that entity.
- A NEW kassa gets the whole setup from the ordinary pull (`cursor=0` replays `sync_log`, the version table keeps only the newest
  state per entity). `GET /restore/snapshot?section=cafe_config` returns the same events, current state only, in dependency order
  (tables, menu tiles, groups, dish links, recipes); a client consuming it applies every item like a pulled `cafe_config` payload.
- Kassas that do not know the type ignore it on pull; an old server relays it unprojected (forward-compatible default).

## Cafe loyalty (migration 022, all backwards compatible)
Cashback by customer phone (module switch `loyalty` in the cafe feature profile; spec
`docs/superpowers/specs/2026-12-26-cafe-phase4-loyalty.md`). Shops and kassas with the switch off never emit it.
- `loyalty_entry`: `{"id": "<uuid v7>", "phone": "+998 90 123 45 67", "delta": 5000, "sale_id": "...", "kind":
  "earn|spend|refund_reversal", "created_at": "RFC 3339"}`. One append-only ledger line; balance of a phone = SUM(delta).
  `earn` > 0, `spend` < 0, `refund_reversal` != 0 (cancels the earn and spend of a refunded sale). The kassa writes it in the
  SAME SQLite transaction as the sale / refund (outbox row included).
- Server: `loyalty_entries` (PostgreSQL, PK `(shop_id, id)`, unique `(shop_id, sale_id, kind, phone)`) / `loyalty` map
  (JSON store). `ON CONFLICT DO NOTHING`; a replay (same id, or the same sale/kind/phone under another id) is accepted but
  not relayed again. The phone is normalized (`models.NormalizeUzPhone`); an invalid phone or a kind/sign mismatch is rejected.
- Pull: other kassas `INSERT OR IGNORE` the line into `cafe_loyalty_entries` (whatever their own switch says), never queue it
  again; balances converge. Own-event recovery re-applies an own line whose row is missing.
- Bonus paid is a DISCOUNT of the sale: it is inside `sales.discount_uzs` (the sale payload has no loyalty field), so revenue,
  shift money and fiscal totals only contain money really received.
- Read: `GET /api/v1/loyalty/{phone}` (Bearer, any phone spelling) -> `{phone, balance, entries[20 newest]}`; Telegram
  `/bonus <telefon>`. In the tenant backup (`loyalty_entries`) and in the `loyalty` restore snapshot section. A kassa
  finishing own-event recovery also imports that section once (`INSERT OR IGNORE`, never queued; old servers answer 400 and
  are skipped), so a restored kassa gets every phone's balance back even when ledger events are gone from the log.

## Cafe kitchen preparation times (migration 026, all backwards compatible)
Spec `docs/superpowers/specs/2026-12-28-cafe-kitchen-times.md`. Emitted only by a cafe / fast-food kassa with the kitchen
screen module (`kds`) on; shops and every other kassa never emit it.
- `cafe_prep_time`: `{"ticket_id": "<uuid v7>", "order_ref": "...", "sale_id": "", "order_no": 12, "order_type":
  "dine_in|takeaway|delivery", "station": "Gril", "items": 3, "sent_at": "RFC 3339", "ready_at": "RFC 3339", "prep_sec": 485,
  "late_after_sec": 900}`, entity id = ticket id. Queued in the SAME SQLite transaction that marks a kitchen-screen ticket
  `ready` (KDS "TAYYOR" or the kassa's "Tayyor" in today's orders); one event per ticket that changed. `order_ref` is the
  paid cafe order id, or the open table order id of an unpaid table round (`sale_id` then ""). `station` is the kitchen
  station of all the ticket's dishes ("" = stations module off or a mixed ticket). `items` = dish quantities (modifier
  options not counted). `prep_sec` = `ready_at - sent_at` (a ticket starts cooking when it is sent; there is no separate
  "started" tap). `late_after_sec` = the kassa's red-card threshold at that moment (local setting, default 15 min).
  "Qaytarish" (undo) queues nothing; the next "Tayyor" queues a NEW event for the same ticket.
- Server: `cafe_prep_times` (PostgreSQL, PK `(shop_id, id)` = ticket id) / `prep_times` map (JSON store, entries older than
  92 days dropped). Upsert keeps the newest `ready_at` per ticket; an older replay is accepted and changes nothing. Never
  relayed (not written to `sync_log`): kassas and phones do not use it. Lenient on values (prep_sec clamped 0..86400,
  `late_after_sec` <= 0 -> 900, unknown fields ignored); rejected only without `ticket_id` or with an unreadable `ready_at`.
- Read: Telegram `/kafe` "Oshxona vaqti" block (tickets by the Tashkent day of `ready_at`): count, average, p90 (nearest
  rank), late = `prep_sec >= late_after_sec`, slowest named station by average. Hidden when there is no data.
- Older servers (before migration 026) accept the type via the unknown-type rule: stored and relayed unprojected; kassas
  ignore it on pull (`RemoteOutcome::Ignored`). Nothing is rejected or parked.

## Applying remote events on a kassa (desktop)
Idempotent by `event_id` (table of applied ids, shared with events that came from phones over LAN so
nothing is applied twice). Cursor stored per kassa in `settings`. Apply each event in ONE SQLite
transaction together with recording its id and advancing the cursor; never enqueue the applied event
back to the outbox (no echo).
- `product_upsert`: insert/update master data (name, barcode, prices, pack, flags). **Never overwrite local stock_qty**
  from it. Conflict rule: newer `updated_at` wins; barcode clash with a different product id: keep the local one,
  log a WARN crash-log entry.
- `stock_intake`: `stock_qty += total_base_qty`. `writeoff`: `-= qty_base`.
- `sale`: for every item `stock_qty -= base_qty` (refund sales add back). The remote sale itself is NOT inserted
  into local sales/shifts (those stay per kassa); stock may go negative, that is allowed and shown in Ombor.
- `inventory_audit`: apply the per-item delta the same way the LAN path does today.
- `customer_debt_tx`: apply to the customer balance (create the customer by phone/name if unknown);
  `supplier_tx`: same for suppliers.
- `shift_close`: ignore on kassas (server/Telegram only).
- `loyalty_entry`: insert once into `cafe_loyalty_entries` (see "Cafe loyalty").

## Receipt numbers and kassas
- Each kassa has a **kassa number** (setting, default 1). Receipts display as `K<n>-<local number>`; the stored
  `receipt_number` stays the local per-device counter. The sale payload carries `kassa_no`.
- Shifts stay local to a kassa; each kassa opens/closes its own.

## Phones
- Phone talks to the **server** by default (works from anywhere); the LAN path to the desktop stays as an optional fast path.
- A stocktake from the phone has one event id. If it reaches the desktop by LAN and later by pull, the second arrival is
  dropped by the applied-id table.
- After a server restore the phone re-pushes the events the cloud accepted in the last 30 days (see "Server restore: data
  epoch").

## Owner web back-office (`/api/v1/web/shops/{shop_id}/...`)
- Website cookie session + the shop must be linked to the account (404 otherwise). Every web write is
  ONE event the kassas apply (profile edits use the "Profile sync" events below), processed by `ProcessSyncBatch` exactly like a push, with device id `web:<account id>` and
  `created_by` "Egasi (veb)", so every kassa pulls it.
- `product_upsert`: the full product (stored `cost_price`, `is_active`, `sku`, `track_stock`, `min_qty`/`max_qty` always
  present, `stock_qty` 0 and ignored), `updated_at` = max(now, stored + 1 ms) so the web edit wins the catalog rule. A
  barcode used by another product of the shop (also archived) is refused before any event (the server merges by
  barcode). Optional `expected_updated_at` gives 409 `stale`.
- Stock: `stock_adjust` (+N / -N with a reason), `stock_intake`, `writeoff`. There is no "set stock to X".
- Ledgers: `supplier_tx` payment (`delta_uzs` = -amount), `customer_debt_tx` payment (never above the current debt).
- `staff_upsert`: the PIN is hashed on the server in the desktop format (`pbkdf2-sha256$100000$<salt>$<hash>`); an edit
  without a new PIN re-sends the stored hash. The owner row (`owner` / `egasi`) is never written from the web.

## Compatibility
No shops run the old protocol, so the legacy token is kept only for the owner's own shop (`default`).

## Weighed products (tarozi)
A product with `is_weighed = true` is stored and moved in **grams** (the integer base unit stays the rule):
`stock_qty`, `min_stock_qty`, intake `total_base_qty`, writeoff `qty_base`, sale item `base_qty`/`input_qty`, audit counts are all grams.
`sale_price`, `cost_price`, `unit_price`, `unit_cost` are per **kilogram** (so'm/kg), `pack_qty = 1`.
Line total = round_half_away(unit_price * base_qty / 1000). Display: kg with up to 3 decimals (`1,250 kg`).
Stock delta rules for remote events are unchanged (they add/subtract grams).
Fiscal providers expect quantity x1000 per unit, so grams map to it one-to-one for kg items.
Products also carry an optional `unit` (`dona` | `kg` | `litr` | `metr`, default `dona`; absent or empty with `is_weighed = true` means `kg`).
Every measured unit (`kg`, `litr`, `metr`) keeps `is_weighed = true` and behaves exactly like kg: quantities are integer thousandths
(g, ml, mm), prices are per whole unit. Scale-label barcodes (`2 PPPPPP WWWWW C`) apply to `kg` products only. The unit never changes on a
product with stock or history.

## Pull cursor safety
`GET /sync/pull` also returns `latest_seq` (highest seq of the shop's log, 0 if empty). If a client's stored cursor is greater than
`latest_seq`, the server log was reset: the client must reset its cursor to 0 (replay is idempotent through applied event ids).

## Server restore: data epoch
The server keeps one random id, the data epoch (table `server_epoch`, migration 030, PostgreSQL only). It is returned as
`data_epoch` in `GET /health` and in every push reply, and as the `X-Data-Epoch` header on both. The restore runbook rotates it
after the database is restored from a backup (`docs/ops/README.md`).

The desktop stores the last epoch it saw in the setting `server_data_epoch` and checks it on every health check and push reply
(`Database::apply_server_epoch`, `desktop/src/db/outbox.rs`):
- no epoch in the reply (old server, JSON store): nothing happens, the stored value is kept;
- first epoch ever seen: it is only stored;
- a different epoch: every outbox row with `status = 'synced'` and `synced_at` in the last 30 days goes back to `pending`
  (attempts reset) in the same transaction that stores the new epoch. The rows are pushed again in insertion order, and the
  cashier sees "Server tiklandi: N ta hodisa qayta yuborilmoqda". Push is idempotent, so events the server still has change
  nothing. `failed` rows are not touched.

Synced rows older than 30 days are pruned on the kassa (`prune_synced_queues`), so a backup older than that loses events
for good.

The phone (`mobile/`) does the same for its own events (`mobile/lib/core/services/epoch_logic.dart`, wired in
`app_controller_sync.dart`):
- every event the **cloud** accepts is kept in an archive (SharedPreferences key `baribiz_event_archive`, versioned JSON
  `{"v":1,"shop":"<outbox shop tag>","entries":[{"acked_at":"...","event":{...}}]}`), at most 30 days old (by ack time)
  and at most 3000 entries (oldest dropped). Rejected events are not archived; a bad entry is skipped on load;
- the last epoch is stored per cloud host (`baribiz_data_epoch`, `{"v":1,"host":"...","epoch":"..."}`) and checked on the
  cloud `/health` of every sync cycle and on every push reply (`data_epoch`, else the `X-Data-Epoch` header). The LAN route
  (a desktop kassa) is ignored. Same rules as the desktop: no epoch = nothing, first epoch = only stored, a different epoch
  puts the archived events back at the front of the outbox (ids already queued are skipped) and the normal push loop sends
  them; the user sees "Server tiklangan: N ta amal qayta yuborildi";
- the archive and the stored epoch are cleared whenever the phone wipes shop data (logout, revoked session, another shop),
  clears the queue (including a queue of another shop) or clears all local data, so events never cross shops.

## Cart removals (`cart_removal`)
One event per product taken off a receipt before payment (line removed, quantity lowered, basket cleared, receipt cancelled).
Payload = the desktop's `cart_removals` row: `{id, shift_id, staff_id, cashier_name, product_id, product_name, qty_base (> 0, base
units or grams), unit, amount (so'm at the receipt's prices), action: remove|decrease|clear|cancel, created_at}`. It is written in
the same SQLite transaction as the local row, under `entity_id = id`. The server stores it once per `(shop_id, id)` in
`cart_removals` (migration 031) and in `sync_log`. It has no stock effect. Other kassas pull it and ignore it.

## Clothing modules (migration 038, all backwards compatible)
Modules `variants`, `exchange`, `seasonal_discounts` (docs/design/business-types.md). They are on by default only for the
clothing business type; a shop that never saved a module profile keeps the grocery set (the new modules stay off).
Parsing / validation: `backend/internal/models/clothing.go`. The single-shop JSON store accepts and relays the two new events
without projecting them.

- **`product_variant_upsert`** (`entity_id` = variant id). Payload `{id, product_id, size, color, sku, barcode ("" = none),
  sale_price (int UZS or null = the product's price), stock_qty, is_active, created_at, updated_at}`. Missing `id` / `product_id`
  is rejected. Last writer wins by `updated_at` (a stale edit is accepted, not relayed). `stock_qty` is IGNORED (a new variant
  starts at 0, an existing one keeps its stock); `product_id` is fixed at creation. A barcode already used by another variant of
  the shop is not an error: the variant is stored without it and the relayed payload carries `"barcode": ""`,
  `"barcode_requested": "<sent>"`, `"barcode_conflict": true` (same shape as the product SKU rule). Stored in `product_variants`.
- **`sale`** gains optional fields. Items: `variant_id`, `variant_label` (e.g. `"Ko'ylak · M · Qora"`), `discount_uzs` (the seasonal
  line discount, already subtracted from `line_total`), `discount_name` (rule name). Sale: `exchange_id` (the same value on the
  refund record and the new sale of one exchange). A line with a `variant_id` the server knows moves that variant's stock by the
  same delta as the product (sale `-base_qty`, refund `+base_qty`); the product keeps the aggregate. An unknown variant id only
  moves the product. A refund only reverses the lines it carries: an exchange refund may cover part of the original receipt.
- **`stock_intake`** gains optional `variant_id`: stored with the delivery; a known variant also gets `total_base_qty`.
- **`discount_rule_upsert`** (`entity_id` = rule id). Payload `{id, name (1..80 chars), percent (1..90), starts_on, ends_on
  (YYYY-MM-DD, starts_on <= ends_on), scope: all|category|products, categories (<= 50 names), product_ids (<= 500), is_active,
  created_at, updated_at}`. Invalid = rejected. Last writer wins by `updated_at`; deleting a rule is `is_active: false`. The kassa
  applies the rules (the server keeps and relays them, table `discount_rules`).
- `GET /api/v1/products`: each product carries `variants` (active only, sorted by size then color; omitted when none), one query
  per page. `restore/snapshot` `sales` items carry the four item fields and the sale `exchange_id` when set (variants and rules are
  restored from `sync_log` / the daily backup).

## Profile sync (migration 041, all backwards compatible)
Data that used to stay on one kassa (docs/research/sync-coverage.md). Parsing / validation: `backend/internal/models/profile_sync.go`
(server) and `desktop/src/db/profile_sync.rs` (kassa). Every event is written in the SAME SQLite transaction as the local change.

Common conflict rule: **the newest `updated_at` wins** (server: newer or equal; kassa: strictly newer). An **absent field keeps the
stored value** (a partial edit never wipes data; a name is never blanked: `""` means keep). An event **without `updated_at`** is a
kassa's one-time seed of what it had before this version: it only creates a missing row or fills an empty field, never overwrites.
A stale event is accepted (marked synced) but not relayed. Local stamps are max(now, stored + 1 ms), so the next local edit always
wins over a remote stamp from a clock that runs ahead. Web edits use the same rule (`webStamp`).

- **`customer_upsert`** (`entity_id` = customer id). Payload `{id, full_name (customer's name; `name` also accepted), phone, notes
  (<= 300), created_at, updated_at}`. Never carries or changes the debt (only `customer_debt_tx` does). Server: `customers` row
  (created with balance 0 when unknown), stamp in `customers.profile_updated_at` (`updated_at` keeps meaning "last ledger change").
  Kassa: found by id, else by phone, else created with debt 0; a phone that another local customer has is kept local (WARN).
  Emitted on create (Nasiya form, nasiya checkout) with all fields, and when a checkout learns a phone (only `phone`).
- **`supplier_upsert`** (`entity_id` = supplier id). Payload `{id, name, phone, notes, deadline_at (YYYY-MM-DD or "" = none),
  created_at, updated_at}`. Same rules; emitted on create (Ta'minotchilar form, Kirim auto-create) and whenever the payment
  deadline changes (edit, or cleared by a payment that settles the debt): then only `deadline_at`.
- **`shop_settings`** (`entity_id` = `shop`). Payload `{settings: {key: value}, updated_at}`. Only these keys sync:
  `store_name` (<= 80, never blank), `store_phone` (<= 32, printed on receipts instead of the owner phone when set),
  `receipt_address` (<= 60), `receipt_tagline` (receipt header line, <= 40), `receipt_footer` (<= 60). Any other key is dropped
  on both sides: printer name / transport / language, paper width, copies, cut, encoding, drawer, auto print, kassa number, PINs,
  tokens, the owner phone (PIN recovery) and the theme stay on each kassa. Last writer wins **per key** (server table
  `shop_settings`: `settings` + `stamps` JSON; kassa setting `shop_settings_stamps`); a local save sends only the keys whose value
  changed, and the server relays only the keys that won.
- **`quick_products`** (`entity_id` = `quick_products`). Payload `{groups: [{id, name (2..40, unique), position, items: [product
  id]}] (<= 12 groups, <= 60 products each), updated_at}`. One document per shop, last writer wins on the whole layout; no
  `groups` key = nothing to apply; `[]` = remove all. Products unknown on a kassa stay in the layout and show once they arrive.
  Server table `quick_products`. Emitted by every local change of the quick buttons (create / rename / delete / reorder a group,
  add / remove / move a product).
- **`product_upsert`** gains optional `mxik` (17 digits or ""), `package_code` (<= 10 digits or ""), `vat_percent` (0..100). Sent
  only when the kassa has a `product_tax` row; changing the codes on a kassa bumps the product's `updated_at` and queues a
  `product_upsert`. Applied only when the upsert itself wins; an invalid field is dropped (WARN) without losing the rest of the
  edit. Server columns `products.mxik / package_code / vat_percent` (NULL = never sent), returned by the web product API.
- Web back-office: `POST/PUT /customers[/{id}]`, `POST/PUT /suppliers[/{id}]`, `GET/PUT /settings`, `GET/PUT /quick-products`
  and the tax fields of `POST/PUT /products[/{id}]` each write ONE of these events (see openapi).
- Older kassas and the phone app ignore the new event types (pull applies unknown types as `Ignored`; the phone reads the
  catalog only and ignores unknown product fields). Older servers store and relay them verbatim.

## Stock rules (v2.1, from the code review)
- **Stock only moves through events**, never through `product_upsert`: the server ignores `stock_qty` in `product_upsert` (inserts new
  products with 0), clients never apply it from remote upserts.
- New event `stock_adjust`: payload `{id, product_id, barcode, delta_base (signed integer, grams for weighed), reason ("initial"|"manual"), created_by, created_at}`.
  Emitted when a product is created with initial stock, or when the Ombor edit form changes `stock_qty`. Applied everywhere as `stock += delta_base`.
- **No clamping anywhere** while applying events (server and kassas): stock may go negative. The originating kassa validates its own
  entries (sale, writeoff) against its local stock. Server `writeoff`/`inventory_audit` no longer use GREATEST(0, ..).
- Stock-only changes never bump a product's `updated_at` (that timestamp is for master-data conflict resolution).
- A remote stock event for a product the kassa does not know yet is **deferred** (retried later), not dropped.
- Changing `is_weighed` on a product that has stock or history is refused (kg <-> dona needs an explicit conversion path).
- `sync_log` is complete only from migration 003 onwards (no backfill); the owner's `default` shop started empty on the new server.

## Tenant data coverage (what the server can restore)
Goal: the server holds a complete, restorable copy of every shop. Honest status per kind of shop data (PostgreSQL store; the
single-shop JSON store keeps no structured customers/suppliers and has no restore endpoint):

| Shop data | Where the server keeps it | Not covered / caveats |
|---|---|---|
| Products (master data, prices, `pack_qty`, SKU, `is_weighed`, `is_active`) | `products` (event `product_upsert`) | Product photos / any fields the desktop does not put in the payload. |
| Stock levels | `products.stock_qty`, moved only by events (sale, refund, intake, writeoff, audit, `stock_adjust`) | Reflects the events the server received; stock changes made on a kassa that never synced are missing. |
| Sales, receipts, items (incl. unit cost snapshot, `marking_code`) | `sales`, `sale_items` (+ `kassa_no`, migration 007) and `sync_log` | Fiscal data (`fiscal_receipts`, `product_tax`) is NOT synced. A refund is its own sale row (`is_refund`); the link to the original sale (`refund_of_sale_id`) is in the payload only for refunds of cafe sales (see above). Sales with `kassa_no` 0 (old senders without it and without a registered device) cannot be fetched per kassa. |
| `sold_markings` (DataMatrix anti-resell table) | Derivable from `sale_items.marking_code`; the table itself is not synced (each kassa also keeps `remote_markings` learned from other kassas' sale events) | A restoring kassa must rebuild it from restored items. |
| Shifts, X/Z results | `shifts` (event `shift_close`, + `kassa_no`) | Only CLOSED shifts are synced; an open shift lives on its kassa only. Z-report prints / backups files are local. |
| Customers (Nasiya) and balances | `customers` + `customer_debt_txs` (event `customer_debt_tx`), balance = exact sum of ledger deltas | A customer that never had a ledger line is not on the server (no creation event); `notes` and later edits of name/phone are not synced. Balances are never clamped, so a desktop that clamped a payment at zero may differ from the server sum. |
| Suppliers and balances | `suppliers` + `supplier_txs` (event `supplier_tx`; intakes from senders that do not emit `supplier_tx` book `si-<intake id>`) | `deadline_at` and `notes` are not synced; same "no creation event" caveat as customers. |
| Intakes (kirim), writeoffs, stock adjustments, inventory audits (+items) | `stock_intakes`, `stock_writeoffs`, `stock_adjustments`, `inventory_audits`, `inventory_audit_items` | Served only inside the daily backup / `sync_log`, not in `restore/snapshot` sections. |
| Every accepted event, verbatim | `sync_log` (JSONB, per shop, append-only) and `sync_events` | `sync_log` is complete only from migration 003 on. Events rejected as malformed are not stored. |
| Device registry (kassa numbers) | `devices` | |
| Cafe orders (number, type, service charge, kitchen lines) and the feature profile | `cafe_orders`, `cafe_order_lines`, `shop_features` (migration 017) | Orders come back inside the `sales` snapshot section (`cafe`). |
| Cafe configuration (menu tiles, modifier groups, dish links, recipes, tables) | `cafe_config` (event `cafe_config`, migration 018), current state per entity | Open (unpaid) table orders are NOT synced (they live on their kassa). The kitchen printer name stays per kassa. |
| **Settings** (store name, kassa no, language, theme, ...) | NOT synced | Re-enter on a rebuilt kassa (kassa number comes from the licence/pairing step). |
| **PIN hashes** (staff and owner) | Sent inside `staff_upsert` (server `staff.pin_hash`, never returned over HTTP) | A receiving kassa never overwrites an existing owner PIN from an event (see the `staff_upsert` trust rules); a rebuilt kassa gets the owner hash once. |
| **Receipt config** (header/footer, paper width, printer, encoding) | NOT synced | |
| **Held (parked) carts** | NOT synced | Lost with the kassa. |
| Cart removals (lines taken off before payment) | `cart_removals` (event `cart_removal`, migration 031) and `sync_log` | Rows written before this version stay local. |
| Clothing: product variants, discount rules | `product_variants`, `discount_rules` (events `product_variant_upsert`, `discount_rule_upsert`, migration 038) and `sync_log` | `restore/snapshot` sections `variants`, `discount_rules` (variant stock in `stock`). |
| Full list of local tables and their sync status | `docs/research/sync-coverage.md` | |
| Crash logs | `crash_reports` (telemetry, not part of tenant backups) | |
| Accounts, shop links, licences | `accounts`, `account_shops`, licence registry (JSON file) | Global, not per tenant: not in the tenant backup; back up the database / licence file with the host script. |

### Customer / supplier ledger projection
`customer_debt_tx` and `supplier_tx` are projected in the same transaction as the event, idempotent twice over: by event id
(`sync_events`) and by ledger line id `(shop_id, id)` (the same line replayed under a new event id changes nothing and is not
re-logged). The party is found like on the desktop: remote id, then phone, then a bare name only when neither side has a phone;
otherwise it is created with the id the event carries. The balance moves by a signed delta: customers `debt +amount`,
`payment -amount`; suppliers `delta_uzs` when present, else `debt|intake +amount`, `payment|advance -amount`. A sum of deltas
is commutative, so out-of-order delivery converges. A ledger event whose payload the projection cannot use (no id, amount <= 0, unknown type, non-integer amount) is still ACCEPTED
(as before, so a bad line never blocks a terminal queue) and kept verbatim in sync_log, but not projected; the server logs it.
Events accepted before migration 007 are projected once at start-up from
`sync_log` (`tenant_state_backfill` marker).

## Catalog conflict rule, SKU rule, paging (v2.2)
- **One rule for product master data (name, prices, SKU, `is_active`, ...): the newer `updated_at` wins.** A `product_upsert`
  whose `updated_at` is strictly older than the stored row changes nothing and is NOT relayed (so a stale offline edit, also a
  stale `is_active: true`, can never undelete or overwrite a newer edit). Equal timestamps: the later arrival applies.
  The server's `products.updated_at` moves only through `product_upsert` (never through sale, intake, writeoff, audit or
  stock_adjust). `POST /api/v1/products` goes through the same event path and is stamped with the server receive time.
- **SKU rule.** Per shop, one ACTIVE product owns an SKU (case-insensitive; unique index `uq_pg_s_products_sku_active`, only
  for non-empty SKUs). When a `product_upsert` carries an SKU that another active product of the shop already owns, the later
  event (the one the server processes second; the server is the only arbiter) is stored with the first free suffix:
  `879` -> `879-2` -> `879-3` ... The relayed pull payload then carries `sku` (the FINAL value), `sku_requested` (what the sender
  wanted) and `sku_conflict: true`. A kassa applying such an event SHOULD adopt the final `sku` and tell the owner; clients that
  ignore the extra fields still work (their local SKU stays, the server and the other clients hold the suffixed one). Inactive
  products do not hold an SKU. Weighed (scale) products follow the same rule; a suffixed SKU is not numeric, so it never
  matches a scale label (safe: no wrong product is sold). Existing duplicates were repaired by migration 016 (the oldest
  product keeps the SKU, the others get `<sku>-<id>`).
- **`GET /api/v1/products` paging.** `limit` default 200, honoured up to 2000. Order `(name, id)`. A full page sets the
  `X-Next-Cursor` response header; pass it as `after` for the next page, stop when the header is absent. The body is still a plain
  array (`envelope=1` gives `{items, next}`). `GET /restore/snapshot?section=products` remains the bulk alternative.
- **Shift lists** (`GET /api/v1/shifts`) are ordered by opened time (newest first), then id; `shift_number` is only a per-kassa
  label (use `kassa_no` + `shift_number`). Cursors from older servers are still accepted.
- **Build stamp.** Every response carries `X-Server-Version`; `GET /health` returns the same `version` and answers 503 when the
  database does not respond.

## Restore snapshot: `GET /api/v1/restore/snapshot`
Auth: shop Bearer + `X-Device-ID` (licence / device rules as for pull). Query: `section` = `products|customers|suppliers|sales|shifts|cash_ops|cafe_config|loyalty|stock|variants|discount_rules|price_lists|modules|staff`,
`kassa_no` (required for `sales` and `shifts`; their rows carry the kassa that issued them), `cursor` (opaque, from the previous
page), `limit` (default 200, max 500). Reply `{"section","items":[...],"next_cursor":"","more":bool,"server_time"}`; call again
with `next_cursor` while `more` is true. Keyset pagination: stable while new events arrive. Item shapes mirror the event
payloads (see `SnapshotPage` in `backend/api/openapi.yaml`): `sales` = the `sale` payload with nested `items` (plus `cafe` on cafe sales and `refund_of_sale_id` on linked refunds, both absent otherwise), `shifts` = the
`shift_close` payload + `kassa_no`, `products` = `product_upsert` payload + current `stock_qty`, `customers`/`suppliers` = party
objects (`record: customer|supplier`, balance in `debt_uzs`) followed by their ledger lines (`record: customer_debt_tx|supplier_tx`),
`cafe_config` = `cafe_config` event payloads (current state per entity, deletions as `data: null`, dependency ordered).
`loyalty` = `loyalty_entry` payloads of the whole shop (ordered by id, empty when loyalty was never used).
A restoring kassa should apply `customers`/`suppliers` as authoritative balances (set, do not replay on top of existing data).

### Snapshot bootstrap (new kassa, "Serverdan tiklash")
A young desktop database (never pulled; no products, sales, intakes or applied remote events; evaluated once at
start-up, setting `snapshot_bootstrap`) and the owner's Sozlamalar > Sinxronizatsiya > "Serverdan tiklash" build the
kassa from the snapshot instead of replaying `sync_log` from seq 0, so `SYNC_LOG_RETENTION_DAYS` can prune old rows.
- Every page carries `log_seq`: rows and `log_seq` come from ONE REPEATABLE READ snapshot, and every `sync_log` writer
  holds the per-shop advisory lock, so the page is exactly the state after the events with seq <= `log_seq`.
- Bootstrap sections (shop-wide, no `kassa_no`): `stock` (`record` product {id, stock_qty} / variant {id, product_id,
  stock_qty}; up to 20 000 rows per page), `variants`, `discount_rules`, `price_lists` (`record` price_list /
  product_price / customer_price_list), `modules` (`record` business_modules / cafe_features), `staff`
  (`staff_upsert` payloads with `pin_hash`; 403 `kassa_only_section` for phones). Items are the pull event payloads.
- Order: `stock` first; all its pages must share one `log_seq` = C (else re-read, up to 3 times, else retry next
  cycle). Then `products, variants, staff, modules, discount_rules, cafe_config, customers, suppliers, price_lists,
  loyalty`, applied through the same code as pulled events. Import is one SQLite transaction: refused while the
  outbox has pending events; clears `applied_remote_events` and `deferred_remote_events`; stock is SET from the
  `stock` rows only (never from `products`); pull cursor = C; own-event recovery marked done.
- Why it is exact: stock reflects exactly seq <= C and the pull resumes after C. The other sections are read later
  (seq >= C) and replaying (C, page seq] over them is idempotent: master data is last-writer-wins by `updated_at`,
  ledger and loyalty lines are keyed by their own ids (party balances are rebuilt from the lines).
- A server without the sections or without `log_seq` (400 `invalid_section`, 404, 501) falls back to the legacy
  replay (`snapshot_bootstrap = unsupported`). While a bootstrap is pending the pull waits.
- Not in the snapshot: settings, receipt config, held carts, local sales / shifts history (per-kassa `sales` /
  `shifts` sections exist but are not imported by the bootstrap).

## Daily per-tenant backup and `tenantrestore`
The server (PostgreSQL mode) writes, when `TENANT_BACKUP_DIR` is set, one file per shop per day at `TENANT_BACKUP_AT` (default
`03:40` server local time): `$TENANT_BACKUP_DIR/<shop_id>/<YYYY-MM-DD>.ndjson.gz` (dir 0700, file 0600, temp file + rename, last
`TENANT_BACKUP_KEEP`=14 kept). Content: manifest line, every row of the structured tables and of `sync_log`/`sync_events`/
`devices` as `{"t":table,"r":row}` lines, and a footer with per-table counts (a truncated file is refused). Read through a
REPEATABLE READ transaction with server-side cursors: memory stays flat. Logs are one summary line per shop (counts, bytes), never
row contents. With `TENANT_BACKUP_AGE_RECIPIENT=age1...` files are age-encrypted (`.ndjson.gz.age`, library `filippo.io/age`);
without it the files are plain gzip, so protect the directory (disk encryption / the host script).

Restore: `DATABASE_URL=... go run ./cmd/tenantrestore --shop NEWSHOP --file <file> [--identity key.txt] [--force]`. One
transaction, every row re-keyed to `--shop`, `ON CONFLICT DO NOTHING` (a re-run adds nothing, nothing is overwritten); a
non-empty target is refused unless `--force` (merge). The `sync_log` sequence is advanced past the restored rows.

## Guest calls from table QR cards (cafe module `qr_call`)

Not an outbox event and not in the pull: guest calls are ephemeral (15 minutes). Spec:
`docs/superpowers/specs/2026-12-27-cafe-qr-call.md`.

- Guest page: `POST /menu/{token}/call` (public form, `t` = table ref, `kind` = `waiter|bill`) stores a row in `qr_calls`.
- Kassa: while `CafeFeatures.qr_call_on()` the sync worker (after the heartbeat step) every ~10 s first sends the ids the
  cashier / waiter dismissed (`POST /api/v1/cafe/calls/ack {"ids": [...]}`, idempotent, re-sent after a failure), then reads
  `GET /api/v1/cafe/calls` (`{calls: [{id, table_ref, table_label, kind, created_at}], server_time}`, live = not acked and
  younger than 15 min). The server list is the truth: a call acked by another kassa / phone disappears on the next poll. With the
  module off nothing is sent. A 404/501 (older server) is ignored.


## End-to-end tests (CI job `e2e`)

`desktop/src/sync/e2e_tests.rs` proves the protocol against a LIVE server: the Go server built from the same commit runs
on PostgreSQL, and each simulated kassa is a real desktop SQLite database (temp folder) driven by the real sync worker
cycle (`run_sync_cycle`), without UI. The owner's web back-office is the real `/api/v1/web/*` API. One test runs the
scenarios in order (they share one shop and the server restart):

| # | Scenario | Checked |
|---|---|---|
| setup | web register (account + trial shop, cookie session), kassas sign in with `POST /api/v1/auth/login` (per-device token) | |
| 1 | product created on A with stock, A sells, push, B pulls | B / server stock move exactly once; replayed pulls change nothing |
| 2 | A edits offline, B edits later, B pushes, then A | the newer `updated_at` wins on A, B and the server; A's stale edit loses |
| 3 | web price change, web `stock-adjust`, web product create + stock | `product_upsert` / `stock_adjust` reach both kassas |
| 7 | web `POST/PUT /customers`, `PUT /settings` | `customer_upsert` (incl. rename) and `shop_settings` reach both kassas |
| 4 | `UPDATE server_epoch` via `psql` | both kassas re-queue (`restore_resent > 0`) and re-push; `sales` and `sync_log` row counts and stock unchanged |
| 5 | fresh kassa C, `arm_snapshot_bootstrap_if_young` | bootstrap from `/restore/snapshot` completes; C's catalog + stock equal A's and B's |
| 6 | server stopped, A and B sell, server restarted | events wait (never parked), queues drain, server gets every sale once, all three kassas agree |

The module is compiled only with the cargo feature `e2e`, so the normal `cargo test` never needs a server.

Run it like CI does (Linux; the job installs the Slint / serialport build packages listed in `.github/workflows/ci.yml`):

```bash
# 1. PostgreSQL with an empty database, e.g. docker run -e POSTGRES_USER=baribr -e POSTGRES_PASSWORD=baribr -e POSTGRES_DB=baribr_e2e -p 5432:5432 postgres:16
export DATABASE_URL=postgres://baribr:baribr@localhost:5432/baribr_e2e?sslmode=disable E2E_DATABASE_URL=$DATABASE_URL
export SYNC_TOKEN=e2e-only-sync-token-not-a-secret PORT=18080 PUBLIC_BASE_URL=http://127.0.0.1:18080
export WEB_ALLOWED_ORIGINS=http://e2e.local E2E_WEB_ORIGIN=http://e2e.local E2E_SERVER_URL=http://127.0.0.1:18080
export LICENSE_SIGNING_KEY=$(openssl rand -base64 32) LICENSE_STORE_PATH=/tmp/e2e/licenses.json UPDATES_DIR=/tmp/e2e/updates
export E2E_SERVER_BIN=/tmp/e2e/baribiz-server E2E_SERVER_LOG=/tmp/e2e/server.log E2E_SERVER_PIDFILE=/tmp/e2e/server.pid
export E2E_SERVER_CTL=$PWD/scripts/e2e/server.sh
mkdir -p /tmp/e2e/updates && (cd backend && go build -o "$E2E_SERVER_BIN" ./cmd/server)
# 2. server, scenarios, stop
bash scripts/e2e/server.sh start
(cd desktop && cargo test --features e2e e2e_tests -- --nocapture --test-threads=1)
bash scripts/e2e/server.sh stop
```

Needs `psql` on the PATH (epoch rotation and exact row counts). Use an empty database: the test asserts exact counts for
its own shop only, but the server's signup limits apply per IP. The scenarios take well under a minute; the job's time is
the first compile of the desktop crate (cached afterwards).
