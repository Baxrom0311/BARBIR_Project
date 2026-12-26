# Audit: desktop-money-domain (read-only, no builds, no tests run)

Scope read: `db/sales/{mod,checkout,refund,queries}.rs`, `db/staff.rs`, `db/shift_report.rs`, `db/customers.rs`, `db/intake.rs` (incl. write-offs), `db/analytics.rs`, `db/products.rs` (upsert), `db/security.rs`, `db/remote.rs` (apply of remote sale/customer/supplier events), `db/migrations.sql`, `cart_logic.rs`, `weight.rs`, `view/pay_entry.rs`, `view/refresh.rs` (refund/shift views), `view/receipt.rs`, `callbacks/{checkout,auth,cashop,nasiya,writeoff,suppliers,shift}.rs`, `hardware/printer.rs` (X/Z build), `license/*`, `fiscal/queue.rs`.

## Summary

The core sale path is well built. One SQLite transaction does stock, `unit_cost` snapshot, payment split, shift totals, nasiya ledger, outbox and DataMatrix. Payment math (`resolve_payment`) always sums to the total. Weighed rounding is i128 and correct. No `.unwrap()` or `.expect()` appears in the production money paths. The problems sit at the edges:

- refund authorization and refund split rules;
- a PIN-recovery path that needs no authentication;
- DataMatrix uniqueness across kassas;
- drawer and shift reconciliation, which has no single source of truth;
- profit numbers that disagree or are inflated by data gaps;
- latent fiscal gaps.

## Findings (sorted)

| # | Sev | Where | One line |
|---|-----|-------|----------|
| 1 | P1 | `db/sales/refund.rs:85-107` | A refund split is only checked to sum to the total. A nasiya receipt can be refunded 100% as CASH while the customer's debt stays. |
| 2 | P1 | `callbacks/auth.rs:173-193`, `bootstrap.rs:112`, `auth.rs:11-62` | The unauthenticated "forgot PIN" button writes the activation code to a plaintext file and shows its path. That code lets anyone reset the OWNER PIN. |
| 3 | P1 | `db/remote.rs:795-818` | Remote sales never write `sold_markings`, so the same DataMatrix code can be sold again on another kassa. |
| 4 | P2 | `db/security.rs:161-182` | The PIN failure counter is global and any successful PIN resets it. 4 guesses, then own PIN, repeat: the owner PIN can be brute-forced. |
| 5 | P2 | `printer.rs:277-282`, `view/receipt.rs:224`, `refresh.rs:522`, `staffmgmt.rs` x3 | Z/X "JAMI TUSHUM" = cash+card+debt, gross of refunds and including nasiya. It disagrees with analytics revenue. The Z receipt shows no cash ops, so "Kutilgan naqd" cannot be reproduced from it. |
| 6 | P2 | `db/shift_report.rs:72`, `customers.rs:400-416`, `staff.rs` | `expected_cash` is mutated at 6 sites with no invariant. The breakdown "other" line plugs any drift. Nasiya cash repayments have no `shift_id`. |
| 7 | P2 | `callbacks/nasiya.rs:106-115` + `customers.rs:402-409` | A nasiya cash repayment by someone without a shift (owner/clerk) is booked into the latest open shift of ANY cashier. |
| 8 | P2 | `db/intake.rs:200-206`, `products.rs:300-310`, `analytics.rs` | Profit is inflated or understated: cost 0 allowed, cost = last intake price (not batch or average), write-offs and expiry losses excluded from "Sof foyda". |
| 9 | P2 | `callbacks/cashop.rs`, `staff.rs:862-902` | Cash out/in has no owner approval, no size limit, and the reason can be "Boshqa" with no note. Cash "in" can mask a shortage. |
| 10 | P2 | `view/refresh.rs:289-318`, `callbacks/checkout.rs:270-289` | The refund records only the cashier. The approving owner is not stored. An Ombor session (non-owner clerk) skips the PIN: `authorized || is_ombor`. |
| 11 | P2 | `view/receipt.rs:72-181`, `fiscal/queue.rs:193` | Refunds are never fiscalized. Fiscal enqueue is not in the sale transaction. A refunded sale still gets submitted later. Latent until a provider is enabled. |
| 12 | P2 | `callbacks/checkout.rs:44-59`, `checkout.rs:241` | The discount ceiling is enforced only in the UI callback, on the UI cart subtotal. The DB layer accepts any discount up to the subtotal. |
| 13 | P2 | `db/intake.rs:200-206` vs `products.rs:290-293` | Product save forbids sale < cost, but intake overwrites `cost_price` with no check. Selling below cost becomes possible silently. |
| 14 | P3 | `db/analytics.rs:520-577` | TOP-5 revenue and profit use pre-discount `line_total` and `line_profit`. Daily and period profit use post-discount `net_profit_uzs`. The two disagree whenever a discount is given. |
| 15 | P3 | `db/intake.rs:1156-1179`, `analytics.rs:746` | Expiry looks only at the latest dated delivery. An older expired batch is hidden. `chrono::Local` is used, not Tashkent. |
| 16 | P3 | `db/sales/checkout.rs:327-337`, `migrations.sql` | No open-shift guard in `complete_sale`. No DB-level CHECK `cash+card+debt = total`. No UNIQUE index on `refund_of_sale_id`. |
| 17 | P3 | `db/staff.rs:321-341` | `authenticate_pin` runs PBKDF2 (100k iterations) once per active staff member on the UI thread for every PIN entry. |
| 18 | P3 | `db/sales/mod.rs:435-470` | Legacy `close_shift`/`ensure_open_shift` are dead duplicates that skip handover and held-cart rules. |
| 19 | P3 | `analytics.rs:199,273` | "Chek soni" counts refunded sales, since only `is_refund = 0` rows count. |

## Details

### 1. Refund split lets a nasiya sale be refunded as cash (P1)
`refund_sale_in_shift` with `Some(split)` checks only: all parts >= 0, `cash+card+debt == total`, and `sp.debt <= o_debt` (`refund.rs:88-104`). Nothing ties the refund method to the original payment.

- Scenario: a 100 000 so'm receipt was paid fully on nasiya (`debt_uzs = 100000`). The UI prefills the debt field, but the cash field is editable. Typing cash 100000 and debt 0 passes.
- Result: stock returns, `expected_cash -= 100000`, and `r_debt = 0` so `linked_cust` is `None`. The customer's debt is NOT reduced. The shop is 100 000 down, and the customer still owes it, so the same goods can be "paid" twice.
- Mitigation: the owner PIN is required, but the owner only sees the amounts typed, not the invariant. `execute_refund` just forwards the split.
- Smaller variants of the same hole: refunding a cash sale to "card", and refunding a card sale as cash. The latter takes cash from the drawer for money that never entered it.
- Fix (S): in the DB layer require `sp.debt == min(o_debt, cust_debt)`, with the remainder refunded as cash or card. Also require `sp.card <= o_card` and `sp.cash + (o_debt - sp.debt) >= 0`, i.e. never pay out more cash or card than the sale took. Or drop the free split and keep the "refund as paid" default (the `None` path is already correct).

### 2. PIN recovery needs no authentication (P1; P0 if cashiers can reach a Windows desktop)
Chain:
1. The lock screen (`auth_stage 2`) has `on_auth_switch_to_login` (`auth.rs:173`).
2. It calls `write_activation_code_file`, which writes `shop_password` in clear text to `<data_dir>/activation_code.txt` and puts the full path in the UI error line (`auth.rs:185-190`).
3. Anyone then types that code plus an arbitrary owner name and phone in `on_submit_login` (`auth.rs:11-62`). `verify_shop_password` passes, owner_name/phone are overwritten, and the owner creates a new PIN via `set_ombor_pin`.
4. That calls `sync_owner_staff`, which replaces the owner's `pin_hash` and enqueues `staff_upsert`. The attacker is now the owner (refunds, cost prices, Ombor, staff management, license).

- Only barrier: reading a file in the data directory. On an unlocked Windows 10 monoblok with a touchscreen, Explorer or the Win key is often reachable.
- The code never rotates. `remove_activation_code_file` only deletes the file.
- The `staff_upsert` also propagates the new PIN hash to other kassas and the server.
- Fix (M): do not write the code to disk or show the path on the lock screen. Make recovery require something the cashier lacks: a server-issued one-time recovery token (the shop already has license server contact), or an offline physical recovery card printed at install. At minimum rotate `shop_password` after each use and require the old PIN or a server-side confirmation to change the owner PIN.

### 3. DataMatrix uniqueness is per-kassa only (P1 once there are 2+ kassas)
`sold_markings` is written only by local `complete_sale` (`checkout.rs:316-321`). `apply_sale` for remote events (`remote.rs:795-818`) only adjusts stock, and `docs/SYNC_PROTOCOL.md:120` says the table is not synced.
- Scenario: kassa 1 sells marked code X. Kassa 2 scans the same X (a copied or reused label, or a wrong double scan) and sells it. Both succeed, which is the exact Asl Belgisi violation the table exists to prevent.
- A remote refund also never deletes the marking, so the code stays "sold" on the other kassas.
- Fix (S-M): in `apply_sale`, insert `sold_markings` (INSERT OR IGNORE) for each item that has `marking_code` when the event is a sale. DELETE them when it is a refund. Better: derive from `sale_items.marking_code` of all synced items, so a restored kassa rebuilds the same state.
- Related, not blocking: the DB layer does not enforce that a marked line has `input_qty == 1`. Only the UI does (`callbacks/cart.rs:528`).

### 4. PIN brute-force counter reset by any success (P2)
`note_pin_attempt(ok)` resets the global counter and persisted counters on any successful verification (`security.rs:163-167`). All PIN checks (`authenticate_pin`, `verify_ombor_pin`, `verify_shop_password`, cash-transfer receiver) share it.
- Scenario: cashier A knows their own PIN. They make 4 wrong guesses at the owner PIN (e.g. in the refund PIN modal), then log in successfully as themselves, which resets the counter, and repeat. About 2 500 cycles cover all 10 000 PINs, with no lockout.
- Also, `authenticate_pin` matches against ALL active staff, so any 4-digit guess that hits any PIN gets that person's role (the refund path then checks the role).
- Fix (S): track failures per client action, not reset by a success of a different identity. Do not reset on a success; decay over time. Or add an exponential delay after N total failures in a window (e.g. 5 per 10 min regardless of successes). Optionally require 6-digit owner PINs.

### 5. Z/X numbers: gross, no cash ops, hidden duplicates (P2)
- `grand = cash+card+debt` is computed in 7 places (printer.rs:282, receipt.rs:224, refresh.rs:522 and :540, staffmgmt.rs:207, :230, :311). It excludes refunds and counts nasiya as "TUSHUM" (takings).
- Analytics "revenue" is `SUM(total_uzs)` including negative refund rows. Same day, one refund: Z says X, analytics says X - refund. Telegram/backend will show a third variant.
- The Z receipt prints `Kutilgan naqd` but omits opening cash, cash ops in/out, transfers and nasiya cash repayments, so the cashier cannot see why the expected number is what it is. `shift_breakdown` (shift_report.rs) has the data but is not used by the printed Z.
- Fix (S-M): one `ShiftTotals` function. Net revenue = sales - refunds; "Tushum" should exclude the debt part. Print opening, cash sales, refunds, out/in, transfers, nasiya cash repayments and expected on the Z. Replace the 7 copies with it.

### 6. `expected_cash` has no invariant (P2)
It is incremented or decremented at: checkout (`checkout.rs:332`), refund (`refund.rs:292`), cash op (`staff.rs:893`), transfer (`staff.rs:941-942`), nasiya repayment (`customers.rs:412`), and set at open. `shift_breakdown` recomputes the parts and ends with `other = expected - sum(parts)` (`shift_report.rs:72`), which silently absorbs any drift or bug instead of flagging it.
- `customer_debt_txs` has no `shift_id`, so nasiya cash cannot be attributed to a shift from the ledger. A crash-free but mis-booked repayment (finding 7) can never be detected.
- Fix (M): add `shift_id` to `customer_debt_txs` (cash method) and compute expected = opening + SUM(parts) in one function. Keep the column only as a cache, and assert equality in `close_shift_inner`. Show a visible warning when `other != 0`.

### 7. Nasiya cash repayment lands in another cashier's shift (P2)
`on_record_nasiya_tx` passes `st.current_shift().map(|s| s.id)` (`nasiya.rs:106`). For an owner/clerk with no shift this is `None`, and `record_customer_debt_tx_in_shift` then picks `ORDER BY opened_at DESC LIMIT 1` of ALL open shifts (`customers.rs:402-409`).
- Scenario: the owner takes 500 000 nasiya cash while cashier B's shift is the latest open. B's `expected_cash` grows by 500 000 and B shows a 500 000 surplus at close.
- If no shift is open at all, the cash is booked nowhere (debt reduced, no drawer trace).
- Fix (S): require an own open shift for cash repayments (error otherwise), or record the repayment as a cash_op "in" for a shift chosen explicitly.

### 8. Profit numbers can be wrong (P2)
- Cost 0 is allowed (`products.rs:290`: only `< 0` rejected). `line_cost = 0` gives profit = 100% of revenue, with no warning anywhere. A shop with a half-filled catalog will see inflated "Sof foyda".
- `cost_price` is overwritten with the last intake price (`intake.rs:200-206`). It is neither FIFO nor weighted average. Old stock bought cheaper is "sold" at the new price, which understates profit after a price rise and overstates it after a fall. The snapshot rule ("unit_cost at the moment of sale") holds, but its input is the latest cost, not the true cost of the item.
- Write-offs (`stock_writeoffs.total_loss`) and expired goods appear only in the journal. They are not subtracted in `analytics.rs`, so "net profit" is gross margin.
- Fix: (S) analytics: flag/exclude lines with `unit_cost = 0` and show a count "cost unknown". (S) subtract write-off loss in the period report or label the number "Yalpi foyda". (M) weighted-average cost on intake: `cost = (stock*cost + qty*new_cost)/(stock+qty)`.

### 9. Cash out/in is unguarded (P2)
A cashier can take any amount up to `expected_cash` out with reason "Boshqa" and no note (`cashop.rs`, `staff.rs:862-902`). A matching "in" raises `expected_cash` so a real shortage disappears at count time. The ops are logged and synced, but nothing requires approval above a threshold.
- Fix (S): owner PIN above a configurable amount; require a note for "Boshqa"; surface big or frequent ops in the Telegram close alert.

### 10. Refund authorization audit (P2)
`on_refund_receipt` skips the PIN when the session is Ombor (`ui.global::<Theme>().get_is_ombor()`, `checkout.rs:277`), which includes the warehouse clerk role (the PIN-gate comment says "owner-only"). The owner PIN path is correct (`auth.rs:273-275`). `execute_refund` stores only the acting cashier; the owner who approved is not recorded in `sales`/outbox.
- Fix (S): record `approved_by` in the refund row/payload; make `is_ombor` shortcut require `is_owner_session`.

### 11. Fiscal gaps (P2, latent)
- `register_sale` is called only from receipt finishing (`receipt.rs:72,89,181`). Refund receipts are never fiscalized, and a pending sale that is refunded before retry is still sent later (`retry_pending` -> `try_submit`), leaving the authority with a sale and no return.
- The `fiscal_receipts` row is created in `register_sale` after commit, not inside the sale transaction. A crash between commit and receipt-finish leaves a sale that is never queued ("durable queue" is durable only from that point).
- Fix (M): enqueue `fiscal_receipts` in `complete_sale`/`refund` transactions; add a refund (return) receipt type per provider; cancel/skip pending sales that already have a refund.

### 12. Discount rule enforced in one place (P2)
`discount_within_limit` is called only in `on_checkout_clicked` and uses `st.subtotal()` from the cart (possibly stale vs live DB prices). `complete_sale` accepts any discount in `[0, subtotal]`.
- New cashiers default to 5%, but a staff row synced from an older kassa without the field gets 100% (`staff.rs:1011`, `COALESCE(?8, 100)`).
- Nothing stops a total that is below cost: the owner (limit 100) or a cashier at 5% on a low-margin item.
- Fix (S): pass the actor's limit into `CheckoutInput` and enforce in `complete_sale` against the DB subtotal; default missing limit to the cashier default, not 100.

### 13. Intake can create negative-margin products (P2)
`upsert_product` rejects `sale_price < cost_price`, but `apply_intake_stock` sets `cost_price = unit_cost` without comparing to `sale_price`. After a supplier price rise every sale of that item is below cost with no warning.
- Fix (S): after intake, flag products with `sale_price < cost_price` ("narx past") in Ombor and in the intake confirmation.

### 14-19 (P3, short)
- **14** Make `query_top_products` use per-sale `net_profit_uzs` proportionally or label as "before discount".
- **15** Pick "earliest unexpired non-empty batch" or track batch quantities; use Tashkent date (a monoblok with a wrong Windows time zone skews expiry but not analytics).
- **16** Add `CHECK(cash_uzs + card_uzs + debt_uzs = total_uzs)` for new rows, a partial UNIQUE index on `sales(refund_of_sale_id) WHERE refund_of_sale_id IS NOT NULL`, and `AND status='open'` on the shift UPDATE in `complete_sale`. The UI cannot reach these today because it is single-threaded and reads `current_shift()` fresh each time.
- **17** Cache per-staff PIN verification cost: verify the PIN against a staff candidate first (e.g. keep a short PIN-prefix salt index) or reduce staff scanned. On the slow monoblok CPU a 6+ staff shop pays several hundred ms to over a second per PIN entry.
- **18** Delete the legacy `close_shift` / `ensure_open_shift` from `sales/mod.rs` (only tests/maintenance use them).
- **19** Count `is_refund = 0 AND NOT EXISTS refund` or expose "net sale count".

## Invariants checked and found correct
- **Payment sums:** `resolve_payment` always gives cash + card + debt = total. Change = tendered - cash owed, never negative. The checkout UI and DB agree. A price change between scan and pay self-heals (cash owed is recomputed from the DB total).
- **Atomicity:** sale, stock, markings, shift totals, nasiya ledger and outbox are one `rusqlite` transaction. A refund is the same.
- **Refund once:** guarded by `already_refunded` inside the transaction, with a single DB mutex. Stock is restored from the original base quantities. The `unit_cost` snapshot is reversed from the original rows. Debt reversal is capped at the customer's current debt, with the remainder paid in cash when no split is given. Markings are released.
- **Money types:** all i64 so'm. Weighed rounding is i128 half-away-from-zero (`weight.rs:55`). Pack math uses base units. Saturating ops on overflow-prone paths.
- **Held carts:** closing a shift with held carts is refused for non-owners.
- **Stale-shift detection** uses Tashkent days. Day bounds use fixed +05:00, which is right (no DST) and `created_at` strings are consistently `Utc::now().to_rfc3339()`, so string range comparisons are valid.
- **Cash transfer** between shifts is atomic and needs the receiver's PIN.
- **Handover accept** is owner-only and idempotent via status.
- **Stability:** no `unwrap`/`expect` in the audited production paths.
- **PIN storage:** PBKDF2-SHA256 with random salt, constant-time compare, persisted lockout across restart (apart from finding 4).
- **License gate** is checked at UI and DB layers independently. Fingerprint collection is cached, so the per-scan check is cheap.

## Architecture notes
- Three divergent "revenue" definitions (shift totals, analytics, backend/Telegram). Centralize in one Rust module and mirror in Go.
- Per-kassa sales stay local by design (`SYNC_PROTOCOL.md:63`). At 3 kassas, desktop analytics and receipts show only that kassa; the owner needs the server or phone for shop-wide numbers. Make the desktop labels say "bu kassa".
- Cross-kassa invariants that hold only locally: DataMatrix uniqueness (finding 3), oversell (stock can go negative by design), customer credit limit (none), refund-once (needs the original sale row, which only the selling kassa has, so this is actually safe).
- Customer matching by exact name when phone is empty can merge two people named alike into one ledger (`checkout.rs:354-368`). It is documented and bounded (only when exactly one match). Consider forcing a phone for nasiya above a threshold.
- A year of data: `query_monthly_history` loads every sale row into Rust (`analytics.rs:460-514`) and `get_period_analytics` is called on every refresh. Replace with SQL `GROUP BY strftime` on a Tashkent-shifted timestamp, or a summary table.

## Suggested fix order
1. Finding 1 (refund rules), finding 2 (PIN recovery), finding 3 (marking sync).
2. Finding 4 (lockout) and finding 12 (discount in DB).
3. Findings 5-7 (one shift-totals source, shift_id on nasiya cash, require own shift).
4. Finding 8 and 13 (cost-0 flag, write-offs in profit, weighted cost, below-cost warning).
5. Findings 9-11 (cash-op approval, refund approver, fiscal queue in transaction and refunds).
6. P3 items.
