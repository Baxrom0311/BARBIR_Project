# Mijoz ekrani (customer-facing display) — 2026-12-28

A cheap tablet, phone, TV browser or second monitor turned to the customer shows the kassa's current receipt live:
lines, discount / bonus / service charge / delivery, a big JAMI, then "Rahmat!" with the change. General kassa
feature for shops AND cafes. **Off by default; while off nothing is published and the page is 404** (shop behaviour,
receipts and sync payloads are unchanged — nothing here is synced).

## Owner flow (Uzbek UI)

Ombor → Sozlamalar → **Kassa va printer** → "Mijoz ekrani" block (under the receipt settings):

- **Mijoz ekrani** toggle. Turning it on creates the page key (first time) and shows the address
  `http://<kassa-ip>:8080/display?k=<key>` with a QR code. The tablet must be on the same Wi-Fi as the kassa.
- **Yangi kalit** — new key; the old address stops working (lost / stolen tablet).
- **Oq fon** — white background; off = black background (default, high contrast).
- **Reklama matni** + **Saqlash** — one line (max 160 chars) shown on the idle screen when the receipt is empty.
- Status line under the block (green / red).

Settings are local to this kassa (`settings` table, not synced): `customer_display_enabled` ("1"),
`customer_display_key`, `customer_display_promo`, `customer_display_light` ("1").

## Screens (the page)

`GET /display?k=` — plain ES5 HTML, no external files (works offline, old Android browsers), polls
`/display/data?k=` every 1.5 s, re-renders only when the JSON changed. Landscape: receipt left (60%), totals right;
portrait: receipt on top, totals below. Fonts scale with the viewport.

- **idle** (empty receipt): shop name (`store_name`), "Xush kelibsiz!", promo text.
- **cart**: one row per line — name, `qty × unit price`, line total; the newest line highlighted and scrolled into
  view; right panel: `Tovarlar (n)` subtotal, `Chegirma`, `Bonus`, `Xizmat haqi`, `Yetkazish` (each only when
  non-zero), **JAMI**.
- **paid**: "Rahmat! Xaridingiz uchun rahmat", `Qaytim <change> so'm` (or `To'landi <total> so'm` without change).
  Shown for 10 s, or until the receipt on the kassa changes (next customer's scan).
- Red banner "Kassa bilan aloqa yo'q" after 10 s without an answer; a 404 says the screen is off or the key is old.

Never shown: cost price, stock, barcode, supplier, profit — `DisplayLine` has only `name, qty, price, total`.

## Data flow

- `desktop/src/customer_display.rs` — `DisplayHub` (process-wide `HUB`: `AtomicBool` enabled + `Mutex` with
  `{version, CartView, paid}`), `cart_view()` (pure, from `&[CartLine]` + `Extras`), `Snapshot` JSON, settings helpers.
- `view::refresh::refresh_cart_ui` — after computing JAMI, if `HUB.is_enabled()` it publishes `cart_view(active
  receipt, {discount, bonus, service, delivery, total})` with `active_cart_signature()`. The version counter moves
  only when the view really changed. No DB writes; the lock is held for microseconds (UI thread never waits on I/O).
- `callbacks/checkout.rs` — after a successful sale (after the post-sale `refresh_cart_ui`) `HUB.publish_paid(total,
  paid, change, method, signature of the receipt now on screen)`. A later `publish_cart` with another signature ends
  the paid screen.
- `sync/local_http/customer_display.rs` — route, checked before the Bearer token like `/cafe/*`. Each poll reads
  the settings on the blocking pool (enabled, key, promo, theme, shop name) and serializes `HUB.snapshot(now)`.
  Huge receipts send only the newest 150 lines (`hidden` = how many older ones were left out).

## HTTP contract

| Request | Answer |
|---|---|
| setting off (any key) | 404 `Topilmadi` |
| missing / wrong key | 404 (counts as a failed auth attempt of that IP; 10/min → 429) |
| `GET /display?k=` | 200 HTML |
| `GET /display/data?k=` | 200 `{"v":12,"mode":"cart","store":"..","promo":"..","dark":true,"lines":[{"name","qty","price","total"}],"hidden":0,"count":2,"subtotal":"79 000","discount":"","bonus":"","service":"","delivery":"","total":"79 000","paid":null}` |
| paid | `"mode":"paid","paid":{"total":"47 000","paid":"50 000","change":"3 000","method":"Naqd"}` |
| non-GET with a good key | 405 |

The KDS / board keys never open this page and vice versa. Headers: `Cache-Control: no-store`, `nosniff`,
`X-Frame-Options: DENY`, `Referrer-Policy: no-referrer`.

## Tests

- `customer_display.rs`: no cost / stock / barcode leak in the JSON; pack and weighed lines; discount / bonus /
  service / delivery rows (blank on a plain receipt); idle with shop name, promo and theme; paid state for 10 s,
  kept on a re-render of the same receipt, ended by the next scan; version moves only on change; off publishes
  nothing and forgets the receipt; 150-line cap; settings / key rotation / promo cleaning / method labels.
- `sync/local_http/customer_display.rs`: off → 404; wrong / missing / old / KDS key → 404 with `bad_key`; page and
  data with the right key; 405; real TCP round-trip without a Bearer token.

## Not done / assumptions

- No payment QR (no Click/Payme static QR setting exists in the app yet); add one next to JAMI when it exists.
- No logo image (shop name text only). One display per kassa (all tablets with the key see the same receipt).
- Cafe table receipts saved as open orders leave the kassa's active receipt empty, so the screen goes idle.
- The address uses the kassa's LAN IP at the time the settings were loaded / toggled; after an IP change, toggle
  off/on or press "Yangi kalit" to refresh the QR.
