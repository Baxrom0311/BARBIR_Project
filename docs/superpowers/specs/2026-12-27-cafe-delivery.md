# Cafe / fast-food: delivery by own couriers ("Yetkazib berish")

Date: 2026-12-27 · Branch: `cafe8-delivery` (v2-cafe); cafe9 (`cafe9-delivery-sync`, 2026-12-28): courier list +
status sync, `/kuryer`, KDS / board badge, held receipts keep delivery details; fix6 (`fix6-delivery`, 2026-12-28):
order-independent status merge, courier re-add sync, COD cash across shifts, remote COD confirm, `/taom` exact match · Module switch: `CafeFeatures.delivery` (already existed, was only
an order-type label).

## Goal

Uzbek fast-food shops take a lot of phone orders and deliver them with their own couriers. Aggregators (Yandex Eats,
Wolt, Express24) need contracts/APIs and are out of scope. Make "Yetkazish" a real workflow: customer phone + address
at the kassa, a delivery fee on the receipt, a courier list, a "Yetkazmalar" screen with statuses, and per-courier money
in the X/Z report. Synced to the server so Telegram `/bugun` counts delivery orders and fees.

**Inert** unless `business_type != shop` AND `order_types` AND `delivery`: no meta, no rows, no new payload keys, receipts
and shift reports byte-identical (the new X/Z block is empty without deliveries).

## Owner / cashier flow (Uzbek UI)

1. Ombor > Sozlamalar > "Biznes turi va modullar": switch on "Buyurtma turi" and "Yetkazib berish" (fast-food preset).
2. Kassa (menu screen): order type segment **Yetkazish** -> the **Yetkazib berish** popup opens:
   - phone (+998 keypad, the same keys as the loyalty popup, `LKey` exported from `cafe_loyalty.slint`);
     on 9 digits the phone's **last address and landmark are autofilled** ("Bu mijozning oxirgi manzili qo'yildi");
   - **Manzil** (required), **Mo'ljal** and **Izoh** (optional, on-screen keyboard);
   - **Yetkazish narxi**: pre-filled from the default, − / + 1 000 so'm, "Standart";
   - payment: **Kassada to'landi** (any method) or **Kuryer oladi (naqd)**.
   "Saqlash" attaches the details to the receipt slot (chip above JAMI: `90 123 45 67 · Chilonzor 9 · +10 000 so'm`).
   Paying a Yetkazish receipt without details re-opens the popup.
3. Pay as usual (NAQD for "Kuryer oladi"). Receipt and kitchen ticket print; the order appears in **Yetkazmalar**.
4. **Yetkazmalar** (from the chip's "Ro'yxat" button or the "Buyurtmalar" overlay header, orange with the open count):
   open deliveries oldest first, then today's finished ones. Row: number, time, address · landmark, phone · note, total,
   payment, status badge, courier. Buttons:
   - Tayyorlanmoqda -> **Yo'lda** (courier picker; couriers from the settings) ; on the way: **Kuryer** (reassign);
   - Yo'lda -> **Yetkazildi** (= the courier came back; for "Kuryer oladi" the cash is handed over now). On another
     kassa's "Kuryer oladi" order (row "· boshqa kassa") the first tap only shows "Naqd pul (60 000 so'm) sotgan kassaga
     topshirilsin (Kassa 2). Tasdiqlash uchun yana "Yetkazildi" ni bosing" (list header + toast); the second tap marks it.
   - **Bekor** = the standard **Vozvrat** of that receipt (Ombor PIN, refund split dialog). The refund marks the delivery
     `cancelled`.
   **Sozlamalar** tab: default fee, courier names (add / remove), MXIK code of the fee fiscal line.

## Design decisions

### Fee: a separate amount on top of the total (like the service charge)
`CafeOrderMeta.delivery.fee_uzs` (i64, 0..=1 000 000) is added in `complete_sale` after discount/bonus and the service
charge: `total = subtotal − discount + service + fee`. It is never discounted, has no cost (part of `net_profit_uzs`, no
`line_profit`), and is not a product line (no stock, no product to maintain). Consistent with the existing service
charge everywhere:
- printed receipt: `Yetkazib berish: 10 000 so'm` under "Oraliq jami", plus phone / address / landmark / note /
  "To'lov: kuryerga naqd" under the order type; on-screen receipt: `YETKAZIB BERISH · +10 000 so'm`;
- fiscal: its own line `Yetkazib berish`, qty 1, price = fee, MXIK from setting `cafe_delivery_mxik` (until set, MXIK-
  requiring providers keep the receipt queued with "MXIK kodi kiritilmagan: Yetkazib berish" — same as the service
  charge);
- kitchen ticket (and kitchen-station tickets): the existing `YETKAZIB BERISH` band + `Manzil`, `Mo'ljal`, `Tel`,
  `Izoh`, `KURYER PULNI OLADI (NAQD)`; no prices.

### Cash on delivery: recorded upfront as a CASH sale, courier balance tracked
Options considered:
1. Record the sale when "Yetkazildi" — needs an unpaid order that is cooked and printed before it is a sale (like table
   orders), duplicating kitchen/stock/order-number logic, and the fiscal receipt could not travel with the order.
2. Record upfront as nasiya (debt) of the courier — pollutes the customer debt ledger and `/qarz`, changes fiscal
   payment type, and bonus/earn rules treat debt specially.
3. **Chosen:** record upfront as an ordinary **cash** sale (kitchen ticket, stock, order number, fiscal receipt all
   unchanged; the receipt goes with the courier). The delivery row remembers `payment = cod`. The shift's expected cash
   includes it at once; the money physically arrives when the courier returns and the cashier marks **Yetkazildi**.
   - A COD sale must be 100 % cash (DB rejects any card / nasiya part; the kassa sends exact cash, no change).
   - Cancel = refund: the refund pays the cash back out, so sale + refund net to zero in expected cash — matching a
     drawer that never received it.
   - X / Z report (screen and print) gets a **YETKAZMALAR** block per courier: delivered count, open count, fees, "Naqd
     topshirdi" (delivered COD), "Topshirishi kerak" (open COD, red) and "Kuryerlarda (kutilgan naqdda bor)".
   - **COD across a shift boundary** (fix6). The core expected-cash formula is NOT changed (main code; the sale is cash
     in the shift that sold it, the refund is cash out in the shift that refunds it). Instead:
     - **Z close guard**: while COD orders sold in this shift are still open (cooking / on the way) the Z screen warning
       lists them (`№12 Ali 60 000, №15 kuryersiz 40 000, va yana N ta`, total "hali kassaga kelmagan"; box 72 px) and
       "Smenani yopish" opens the PIN modal ("Naqd yetkazmalar yopilmagan: smenani yopish uchun egasining PIN-kodi"),
       the same one-shot owner approval as oversell / big cash operations (`pending_z_owner` -> `z_cod_approver`, used by
       exactly one confirm; a cashier PIN is refused). The owner closing his own shift is not asked (like oversell). The
       PIN modal is now drawn after the Z screen in `main.slint` so it shows on top. With a counted difference the stored
       reason gets `· Kuryerlarda naqd: 115 000 so'm (2 ta), egasi ruxsat berdi: <owner>`. Closing a forgotten shift of
       another cashier (K12, `close_shift_as`) is not guarded (that close is already an owner-check case).
     - **"Oldingi smenadan"**: the X / Z courier block (screen and print) also lists COD orders sold in an EARLIER shift
       and settled (delivered or cancelled) during this one — `Oldingi smenadan (2 ta): 100 000 so'm`, then
       `№12 · Ali · yetkazildi  60 000 so'm` / `№15 · kuryersiz · bekor (vozvrat)  40 000 so'm` (screen: at most 3
       orders + "va yana N ta"; print: all). Their cash sits in the earlier shift's expected cash (delivered: the money
       arrives now; cancelled: the refund lowers this shift's expected cash although the courier never collected), so it
       explains a surplus here. Only COD orders (a prepaid order has no cash effect at settle time).
     - New local column `cafe_deliveries.settled_at` (checked ALTER in `migrate_delivery`, rows already settled get
       `updated_at`): local clock when this kassa FIRST saw the order delivered / cancelled (own action, refund or a pulled
       status event); a later cancel of a delivered order keeps it. Query: sale's shift ≠ this shift, sale created no
       later than this shift opened, `settled_at` within the shift (opened .. closed / now), compared with `julianday`.
       Limit: two overlapping shifts on one kassa both list such an order.
   Shift totals, nasiya, analytics and Telegram stay correct without any special case.

### Couriers: synced list, local fee
`settings.cafe_delivery` JSON `{default_fee, couriers: [names]}` (no PIN, no staff accounts: couriers don't log in). Names
trimmed, unique case-insensitively, ≤ 40 chars, ≤ 30 couriers.
- **The courier list syncs** (cafe9) as `cafe_config` kind `courier`: one entity per courier, key = lowercased trimmed name,
  data `{name, sort_order}`, `null` = removed; last writer wins per key like every other kind (`cafe_config_versions`), so two
  kassas adding / removing couriers at the same time converge. `Database::delivery_add_courier` / `delivery_remove_courier`
  store and queue in one transaction; a pulled entity updates the local list (a full list skips a new name). A list saved
  before courier sync is sent with the next add / remove (one-time backfill of names without a version); the courier just
  added / removed is ALWAYS queued with its current state (fix6: re-adding a removed courier used to be skipped because its
  tombstone counted as "sent"). Courier names on delivery rows are plain text (removing a courier
  never touches history).
- The default fee and the fee MXIK code stay per kassa.

### Local data (desktop, `cafe/schema.rs` -> `delivery::migrate_delivery`, idempotent)
- `cafe_deliveries(sale_id PK, order_id, phone, address, landmark, note, fee_uzs, payment, status, courier, created_at,
  updated_at)`, written in the checkout transaction (`orders::insert_order_tx_with_components`).
- `cafe_delivery_addresses(phone PK, address, landmark, updated_at)`: phone -> last address (upsert in the same tx).
- `cafe_remote_deliveries(sale_id PK, order_id, order_no, order_day, phone, address, landmark, note, fee_uzs, payment,
  total_uzs, status, courier, created_at, updated_at)` (cafe9): deliveries sold on ANOTHER kassa of the shop, mirrored from
  its pulled `sale` (`cafe.delivery`, not refunds; `INSERT OR IGNORE`; rows older than 30 days pruned; `kassa_no` from the
  sale payload, checked ALTER, 0 = unknown, used by the "sotgan kassaga topshirilsin (Kassa N)" note). No FK (the sale lives
  on the other kassa). "Yetkazmalar" lists both tables (`DeliveryRow.remote`, "· boshqa kassa"); a remote row can get a
  courier and be marked delivered here, but "Bekor" (refund) stays on the selling kassa. The X/Z courier block counts only
  this kassa's own sales (its shift), with statuses that may have been set on another kassa.
- Status: `cooking -> on_way (courier required) -> delivered`; `on_way -> on_way` reassigns; `cancelled` only via
  refund (`delivery::refund_tx` in `refund.rs`). Every change is synced (see "Status sync").

Validation (Uzbek messages): phone via `validate_uz_phone` (required), address required, fee 0..=1 000 000, payment
`paid|cod`; delivery meta on a non-delivery order or with the module off is refused (never a silent fee).

## Status sync (cafe9, event `cafe_delivery_status`)
- Payload `{sale_id, order_id, status: on_way|delivered|cancelled, courier, updated_at}`, entity id = sale id, queued in the
  same transaction as the change ("Yo'lda" + courier, "Yetkazildi", and the refund cancel with the courier kept). Stamp =
  `max(now, row version + 1 ms)` (the row's `updated_at` is its version).
- Merge rule, identical on every kassa (`delivery::status_wins`) and the server (`models.DeliveryStatusWins`), and
  **independent of arrival order** (fix6; the cafe9 rule let a newer `on_way` beat an older `delivered` when it arrived
  first, so kassas diverged): a total order — status rank `cancelled` > `delivered` > `on_way` > cooking (no event) wins
  regardless of the stamps; within the same status the newer `updated_at` wins (delivered vs delivered too: LWW, the
  server's `delivered_at` follows the winner); an equal stamp goes to the greater courier string; a fully equal version
  applies again (idempotent replay). Rejected alternative: plain LWW — a kassa with a fast clock could reopen a delivered
  order. Residual: an event with an empty courier (cancel of an order nobody picked up) keeps the stored courier, so the
  courier TEXT of a cancelled order can differ between kassas; the status always converges and cancelled orders are left
  out of every courier report.
- A pulled event updates the own row or the mirror row; unknown delivery = ignored; never re-queued.
- Server (migration `027_cafe_delivery_status.sql`): `cafe_orders.delivery_status`, `delivery_courier`, `delivery_status_at`,
  `delivered_at` (set on delivered, kept by a later cancel). JSON store: the same fields in the stored sale's `cafe` object
  (server side only; `Normalize` clears them from sale payloads). Unknown / non-delivery order or a losing status: accepted,
  not relayed.
- Telegram: **`/kuryer`** — today per courier (unassigned first as "Kuryersiz"): delivered count, open count, fees, "Naqd
  topshirdi" (delivered COD), "Topshirishi kerak" (open COD), totals; same rules as the X/Z block (cancelled and fully
  refunded orders left out, "" status = cooking). `/kafe` gets one line after the order counts: `Kuryerlar: 5 ta yetkazildi •
  2 ta ochiq • kuryerlarda naqd: 60 000 so'm (/kuryer)` (only with delivery orders). `CafeCourierStore` in both stores.

### Deploy order (cafe9): server first
- An old server **rejects** `cafe_config` kind `courier` (unknown kind -> `rejected_ids`; the kassa marks the event failed
  and never resends it). So the server must be deployed before kassas that add / remove couriers.
- `cafe_delivery_status` on an old server takes the forward-compatible default (accepted, stored verbatim, relayed
  unprojected): nothing is parked; Telegram just cannot show courier money until the new server runs.
- Older kassas: an unknown `cafe_config` kind is reported as malformed on pull — logged, one WARN entry (operator log) per
  event, skipped and recorded as applied (verified in `db/remote.rs` + `sync/worker.rs`); after the upgrade that kassa gets a
  courier only with its next edit. An unknown event type (`cafe_delivery_status`) is silently ignored. Older kassas do not
  mirror other kassas' deliveries.
- Upgrade all kassas of a shop together where possible (a mixed shop works, just without cross-kassa courier lists).

## Sync and server
- Sale payload: `cafe.delivery = {phone, address, landmark, note, fee_uzs, payment}` (`skip_serializing_if = None`):
  other orders, shops and older kassas are byte-identical; older servers ignore the unknown key (the fee is already in
  `total_uzs`).
- Backend `models.CafeDelivery` + `CafeOrder.Delivery` (omitempty). `Normalize`: dropped unless `order_type = delivery`,
  negative fee rejects the sale, unknown payment = `paid`, texts clipped.
- Migration `025_cafe_delivery.sql`: `cafe_orders.delivery JSONB NULL`, `cafe_orders.delivery_fee_uzs BIGINT DEFAULT 0`.
  JSON store keeps it inside the stored sale. Restore snapshot returns `delivery`.
- `CafeStats.DeliveryFeeUZS` (net of fully refunded orders, same "kept orders" rule); Telegram `/bugun` and the Z-report
  cafe block add `Yetkazish haqi: N so'm` when there were fees (the delivery order count was already there).
- OpenAPI: `CafeDelivery` schema; `docs/SYNC_PROTOCOL.md` updated.

## Tests
- Rust `cafe/delivery_tests.rs`: normalization, status rules, courier settings, per-courier summary and report lines,
  fee on top of the total + profit + payload + reload + address memory + printed receipt / kitchen ticket, shop and
  non-delivery payloads unchanged, refusal off-module / off-type / empty address, COD cash-only, courier flow + summary,
  refund cancels and nets the cash. `fiscal/queue.rs`: fee fiscal line + MXIK filter. `callbacks/cafe_delivery.rs`:
  phone digits, fee steps, slot shifting.
- Go: `models` (parse/normalize), `db` local (fee stats net of refunds) + PostgreSQL twin, `telegram` (fee line).
- fix6 Rust: `delivery_tests.rs` `status_merge_rule`, `status_merge_is_independent_of_arrival_order` (every pair both ways
  + all forwards / backwards), `kassas_converge_whatever_order_status_events_arrive` (two mirrors + the seller),
  `courier_added_again_after_removal_is_synced`, `cod_cash_crossing_a_shift_boundary` (open COD list + warning + reason
  note, carried-in list of the next shift, settle stamp kept), `carried_lines_cap_the_screen_list`,
  `remote_cod_delivery_names_the_selling_kassa`; `flow_tests.rs` `z_close_with_cash_on_delivery_still_out_needs_the_owner_pin`.
- fix6 Go: `TestDeliveryStatusWins`, `TestDeliveryStatusWinsIsOrderIndependent`, `TestLocalCafeDeliveryStatusOrderIndependent`,
  PostgreSQL twin in `TestPostgresCafeDeliveryStatus`; `/taom` exact match first in `TestPostgresCafeReport`.
- cafe9 Rust: `delivery_tests.rs` courier list sync between two kassas (LWW, stale, malformed, unsent backfill), status
  merge rule, status events queued with the change / by the refund, kassa A -> B mirror + status both ways + shift summary
  + stale / unknown / malformed, shop sales not mirrored; `prep.rs` YETKAZISH flags on KDS + board; `cafe_screens.rs`
  board JSON + pages; `staff_tests.rs` + `flow_tests.rs` held delivery receipt survives a restart.
- cafe9 Go: `models` (courier kind, `ParseCafeDeliveryStatus`, `DeliveryStatusWins`, `SummarizeCouriers`, Normalize
  clears status), `db` local (courier LWW, status merge + relay) + PostgreSQL twin (status columns + courier report),
  `telegram` (`/kuryer`, `/kafe` courier line, HTML escaping).

## KDS, order board, held receipts (cafe9)
- Kitchen screen: a delivery ticket shows a blue **YETKAZISH** badge next to its number (also on the "Tayyor" chip):
  `KdsTicket.delivery` / `KdsReady.delivery` (JSON key omitted when false, other tickets unchanged).
- Order board: `/cafe/board/data` adds `"delivery": [order numbers]` (only numbers currently on the board); those numbers
  carry a small "YETKAZISH" line. No address on the board (it faces customers).
- Held receipts: `HeldLine.delivery` (first line only, like `order_type`; `skip_serializing_if = None`, so shop / older
  files are unchanged) stores the attached delivery details; `restore_carts` re-attaches them (re-normalized; an invalid one
  is dropped and the popup asks again).

## Not done / limits
- "Kuryer oladi" by card terminal is not modelled (COD = cash).
- The waiter phone app does not show delivery info.
- A status event that arrives before the other kassa's sale (out-of-order pull) is ignored on that kassa; the server and the
  selling kassa still have it.
- COD cash belongs to the selling kassa's shift even when another kassa marks the order delivered (mark "Yetkazildi" at the
  kassa that sold it, or move the cash); the other kassa now asks to confirm with "sotgan kassaga topshirilsin (Kassa N)".
- `settled_at` for a pulled status is the time this kassa pulled it (an offline kassa learns late), so "Oldingi smenadan"
  may list it in the shift that pulled it.
- The default fee and MXIK code are per kassa.
