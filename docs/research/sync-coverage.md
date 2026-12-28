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
| `customers` (creation, phone learned at checkout, notes) | `customer_upsert` (**profile sync, migration 041**) | `customers` (+ `notes`, `profile_updated_at`) | Existing rows are queued once without a stamp (seed: fills gaps only). The desktop has no rename screen yet; renames come from the web. |
| `suppliers` (creation, Kirim auto-create, `deadline_at`) | `supplier_upsert` (**profile sync**) | `suppliers` (+ `notes`, `deadline_at`, `profile_updated_at`) | Same seed rule. |
| `settings`: `store_name`, `store_phone` (new), `receipt_address`, `receipt_tagline`, `receipt_footer` | `shop_settings` (**profile sync**, per key last writer wins) | `shop_settings` | Printer, paper, copies, kassa number, PINs and tokens stay local by design. |
| `product_tax` (MXIK, package code, VAT %) | optional fields of `product_upsert` (**profile sync**) | `products.mxik / package_code / vat_percent` | Products whose codes were set before this version travel on their next edit. |
| `quick_groups`, `quick_items` | `quick_products` (**profile sync**, whole layout) | `quick_products` | Existing layout queued once (seed). |

## 2. Not synced

| Local data | What is lost if the kassa dies | Recommendation | Priority |
|---|---|---|---|
| `sales.refund_of_sale_id`, `sales.approved_by` | The cloud cannot link a refund to its sale or show who approved it. | Add both to `SaleRecord` with `#[serde(default)]`; add nullable columns on the server `sales` table. Additive, old servers ignore them. | High |
| `fiscal_receipts` (fiscal sign, QR URL, status per sale) | Proof that a receipt was fiscalized. Needed for tax audits once fiscal mode is live. | New event `fiscal_receipt` sent when the status reaches `done` or `failed` `{sale_id, provider, status, fiscal_sign, qr_url, registered_at}`. Server table keyed by `(shop_id, sale_id)`. Do this before any shop goes live with fiscal mode. | High when fiscal mode is on |
| `products.pack_kind`, `products.default_supplier` | Pack label ("Blok", "Quti", ...) and the default supplier for Kirim. | Add to the `Product` payload with `#[serde(default)]` plus server columns. | Medium |
| `settings`: remaining shop keys (`owner_name`, `owner_phone`, receipt copies / cut / encoding / drawer / auto print / refund QR, `shop_profile` JSON incl. fiscal mode and INN, `enforce_marking`, `scale_barcodes`, `tag_*`, `cashop_owner_limit_uzs`, default opening cash, Z blind close) | A rebuilt kassa starts with default switches; a second kassa must be configured by hand. | Shop name / phone, receipt address, header and footer now sync (`shop_settings`, see section 1). The rest: add keys to the allow-list one by one when a shop needs them (copies, cut, encoding, drawer stay per kassa: they depend on the printer). | Medium |
| `settings`: device-local or secret keys (`device_id`, `kassa_no`, `sync_url`, `sync_token`, shop token, `ombor_pin`, `shop_password`, PIN lock counters, `printer_name`, `label_printer_name`, `printer_transport`, `printer_language`, `dark_mode`, backup folder, pull cursor, `server_data_epoch`, licence anchors) | Nothing that belongs in the cloud. | Keep local. Secrets must never leave the device; printer and theme belong to the machine. | Do not sync |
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
