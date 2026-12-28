# Sync coverage: which desktop data reaches the cloud

Date: 2026-12-28. Source: `desktop/src/db/migrations.sql`, the `ALTER TABLE` steps in `desktop/src/db/mod.rs`, every `enqueue_outbox*` call in `desktop/src/`, and `processEvent` in `backend/internal/db/store.go`.

Owner requirement: every piece of shop data must also live in the cloud. This page lists what does and what does not, with a recommendation for each gap. "Synced" means a mutation writes a `sync_outbox` row in the same SQLite transaction and the server stores it (in a table, or at least in `sync_log`).

## 1. Synced tables

| Local table | Event(s) | Server storage | Gaps inside the synced data |
|---|---|---|---|
| `products` | `product_upsert` (create, edit, soft delete) | `products` | `pack_kind` and `default_supplier` (added by `ALTER TABLE`) are not in the `Product` payload. Stock never travels in it; it moves only through events (by design). |
| `sales`, `sale_items` | `sale` (also refunds) | `sales`, `sale_items` | `refund_of_sale_id` (link from a refund to its original sale) and `approved_by` (who approved the refund) are not in `SaleRecord`. |
| `shifts` | `shift_open`, `shift_close`, `handover_accept` | `shifts` | None known. |
| `cash_ops` | `cash_op` | `cash_ops` | None known. |
| `staff` | `staff_upsert` | `staff` | None known (the PIN hash travels on purpose, see SYNC_PROTOCOL.md). |
| `stock_intakes` | `stock_intake` | `stock_intakes` | None known. |
| `stock_writeoffs` | `writeoff` | `stock_writeoffs` | None known. |
| stock corrections | `stock_adjust` | `stock_adjustments` | None known. |
| inventory audits from phones | `inventory_audit` (relayed by the kassa's Wi-Fi server) | `inventory_audits`, `inventory_audit_items` | Not a local desktop table. |
| `customer_debt_txs` | `customer_debt_tx` | `customers` + `customer_debt_txs` | See `customers` below. |
| `supplier_transactions` | `supplier_tx` | `suppliers` + `supplier_txs` | See `suppliers` below. |
| `cart_removals` | `cart_removal` (**new in this change**) | `cart_removals` (migration 031) + `sync_log` | Rows written before this version stay local (no backfill). |

## 2. Not synced

| Local data | What is lost if the kassa dies | Recommendation | Priority |
|---|---|---|---|
| `customers`: creation, `full_name`/`phone` edits, `notes` | A customer with no ledger line does not exist in the cloud. Name/phone edits and notes stay on one kassa. | New event `customer_upsert` `{id, full_name, phone, notes, updated_at}`, last writer wins by `updated_at` (same rule as `product_upsert`). Server: upsert into `customers` without touching `balance_uzs`. | High |
| `suppliers`: creation, `phone`/`notes` edits, `deadline_at` (`update_supplier_deadline`) | Same as customers. The payment deadline is lost. | New event `supplier_upsert` `{id, name, phone, notes, deadline_at, updated_at}`, same rules. | High |
| `sales.refund_of_sale_id`, `sales.approved_by` | The cloud cannot link a refund to its sale or show who approved it. | Add both to `SaleRecord` with `#[serde(default)]`; add nullable columns on the server `sales` table. Additive, old servers ignore them. | High |
| `fiscal_receipts` (fiscal sign, QR URL, status per sale) | Proof that a receipt was fiscalized. Needed for tax audits once fiscal mode is live. | New event `fiscal_receipt` sent when the status reaches `done` or `failed` `{sale_id, provider, status, fiscal_sign, qr_url, registered_at}`. Server table keyed by `(shop_id, sale_id)`. Do this before any shop goes live with fiscal mode. | High when fiscal mode is on |
| `product_tax` (MXIK, package code, VAT %) | Tax codes must be typed again on a new kassa, and other kassas of the same shop do not get them. | Put them in the `product_upsert` payload as optional fields (`mxik`, `package_code`, `vat_percent`); the server stores them on `products`. | High when fiscal mode is on |
| `products.pack_kind`, `products.default_supplier` | Pack label ("Blok", "Quti", ...) and the default supplier for Kirim. | Add to the `Product` payload with `#[serde(default)]` plus server columns. | Medium |
| `settings`: shop and receipt settings (`store_name`, `owner_name`, `owner_phone`, `receipt_*` header, footer, address, tagline, copies, cut, encoding, drawer, auto print, refund QR, `shop_profile` JSON incl. fiscal mode and INN, `enforce_marking`, `scale_barcodes`, `tag_*`, `cashop_owner_limit_uzs`, default opening cash, Z blind close) | A rebuilt kassa starts with default receipts and switches; a second kassa of the same shop must be configured by hand. | New event `shop_settings` with an allow-listed JSON of these keys plus `updated_at`, last writer wins; server stores one JSON row per shop. Apply on other kassas only for shop-wide keys. Never sync the device-local or secret keys listed below. | Medium |
| `settings`: device-local or secret keys (`device_id`, `kassa_no`, `sync_url`, `sync_token`, shop token, `ombor_pin`, `shop_password`, PIN lock counters, `printer_name`, `label_printer_name`, `printer_transport`, `printer_language`, `dark_mode`, backup folder, pull cursor, `server_data_epoch`, licence anchors) | Nothing that belongs in the cloud. | Keep local. Secrets must never leave the device; printer and theme belong to the machine. | Do not sync |
| `quick_groups`, `quick_items` (quick product buttons on the sales screen) | The cashier's button layout is lost with the kassa. | New event `quick_layout` with the whole layout (groups + items) as one JSON document, last writer wins; server keeps one row per shop. Small, rarely changed. | Low |
| `held_carts` (receipts put on hold) | Unpaid receipts in progress. They block shift close, so they are short-lived. | Keep local. They are drafts of a sale; the sale itself syncs once paid. | Do not sync |
| `tag_prints` (price each shelf tag was last printed with) | The "tags to reprint" list starts empty on a new kassa. | Keep local, or fold into `shop_settings` later if shops ask. It can be rebuilt by reprinting. | Low |
| Print log (`logs/print_jobs.log` file, not a table) | Diagnostic history of print jobs. | Keep local; send a summary in the heartbeat if support needs it. | Do not sync |
| `assistant_log` (what the AI assistant proposed and what the owner did) | Audit of assistant actions on this kassa. | Optional: event `assistant_action`, stored only in `sync_log`. The actions themselves already sync through their normal events. | Low |
| `sold_markings` (DataMatrix codes sold here) | Rebuildable from `sale_items.marking_code`, which syncs. | Keep local; rebuild on restore. | Do not sync |
| `remote_markings`, `applied_remote_events`, `deferred_remote_events`, `processed_mobile_events`, `sync_outbox` | Sync bookkeeping of this kassa. | Keep local. | Do not sync |
| `crash_logs` | Already sent to `/api/v1/telemetry/crash` (not part of tenant data). | No change. | n/a |
| Local backups (`VACUUM INTO` files at Z-report), licence files, Kirim draft (`KIRIM_DRAFT_KEY`) | Device files and an unsaved form. | Keep local. | Do not sync |

## 3. Suggested order

1. `customer_upsert` and `supplier_upsert`: most visible gap for the owner (debtor lists and supplier deadlines in the web panel).
2. `refund_of_sale_id` and `approved_by` in the sale payload: small, additive, important for theft checks.
3. `fiscal_receipt` event and tax fields in `product_upsert`: before the first shop turns fiscal mode on.
4. `pack_kind`, `default_supplier` in the product payload.
5. `shop_settings` (allow-listed keys only).
6. `quick_layout`, then the rest as needed.

Every new event must follow the existing rules: written in the same SQLite transaction as the local change, an idempotent server insert keyed by `(shop_id, id)`, and the server accepting unknown types until it is upgraded (it already does).

## 4. Server restore

Re-sending after a server restore now works through the data epoch (`docs/SYNC_PROTOCOL.md`, "Server restore: data epoch"). It only covers what is in the outbox. Everything in section 2 above has never been in the outbox, so a server restore cannot bring it back either. Closing the high-priority gaps also makes the restore complete.
