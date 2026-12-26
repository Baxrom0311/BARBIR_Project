# Audit: mobile/ (Flutter owner/warehouse app)

Read-only review. Nothing was built or run. All paths are relative to `/Users/baxrom/ish_full/BARBIR_Project/mobile`.

## Summary
The app is more careful than its size suggests. The outbox has event-id idempotency, only server-acknowledged ids leave the queue, rejected ids are tracked, there is exponential backoff, tokens go only to confirmed hosts, and all quantities and money are integers. The weak spots are structural:
1. The outbox, catalog and stocktake draft all live in `SharedPreferences` as JSON blobs.
2. Shop identity is derived from a hash of the session token. This breaks any re-login (P1, F1).
3. Local edits that the protocol does not carry are silently reverted by the next catalog pull (F2).
4. A 4-second full-catalog poll.
5. A stocktake based on a cached, possibly stale `expected_qty`.
6. Release builds are signed with the debug key.

## Findings

| # | Sev | Where | One line |
|---|-----|-------|----------|
| F1 | P1 | `core/services/sync_logic.dart:60`, `core/state/app_controller.dart:213-218,528`, `app_controller_sync.dart:336` | After logout, session revoke or password re-login, the queued events are flagged "other shop" and sync is blocked. The only exit is "O'chirish", which deletes unsynced work. |
| F2 | P1 | `core/state/app_controller_catalog.dart:~95-130`, `features/warehouse/product_form_sheet.dart:121-130,286` | Editing the stock fields of an existing dona product changes local stock but emits no `stock_adjust`. The next sync reverts it silently. |
| F3 | P1 | `app_controller.dart:376`, `app_controller_sync.dart:352-360`, `api_client.dart:~191` | Every 4 s the app does health check(s), then a full `GET /products?limit=2000`, a full re-serialise into prefs, and 2 `notifyListeners` that rebuild `MaterialApp`. |
| F4 | P1 | `api_client.dart:fetchProducts(limit:2000)`, `app_controller_sync.dart:354` | A shop with more than 2000 products is silently truncated. Cache and UI lose the rest, and the user can "create" duplicates of products they cannot see. |
| F5 | P2 | `app_controller_stocktake.dart:~118,158-168`, `backend/internal/db/store.go:~700` | Stocktake `expected_qty` comes from the phone cache. The server applies `counted - expected` as a delta, so a stale cache corrupts server stock. |
| F6 | P1 | `android/app/build.gradle.kts:34-36` | The release build is signed with the debug key. No keystore config. |
| F7 | P2 | `app_controller.dart` (`_kOutbox`, `_persistOutbox`, `_persistCatalog`) | Outbox, catalog and movements are JSON blobs in `SharedPreferences`. They are not atomic across keys, the whole blob is rewritten on every mutation, and everything loads on the UI thread at startup. |
| F8 | P2 | `app_controller_devices.dart:96-126` | Logout/revoke keeps the old shop's catalog (with cost prices), movements and stocktake draft on the device. A new login to another shop sees them until a sync replaces them, and not at all while the outbox is foreign-blocked. |
| F9 | P2 | `app_controller_auth.dart:119-141`, `app_controller.dart:118-119` | The PIN brute-force counters are in memory only. Killing the app resets them, which allows unlimited 5-try rounds. No auto-lock on background or idle. |
| F10 | P2 | `app_controller_catalog.dart:~44-52` | The auto-generated barcode `200 + (epochMs % 1e9)` repeats every 11.6 days. A colliding barcode makes `upsertProduct` overwrite the existing product. |
| F11 | P2 | `core/utils/formatters.dart:parseScannerCode` (about line 240) | GS1 to EAN conversion strips only one leading zero. EAN-8 and UPC-A DataMatrix codes never match. The stocktake parser handles this better (`gtinCandidates`), so the two parsers disagree. |
| F12 | P2 | `finishStocktake` (`app_controller_stocktake.dart:~158`) | Local stock is clamped to 0 (`next < 0 ? 0`). The protocol says no clamping, and the server does not clamp. Phone and server disagree until the next pull. |
| F13 | P2 | `AndroidManifest.xml:16`, no `network_security_config`, no `allowBackup=false` | Cleartext is allowed for all hosts at the OS level. The Dart-side guard (`_secureBase`, `isPublicCloudHost`) is good, but it is the only guard. Auto-backup can restore prefs (outbox, PIN fallback) to another device. |
| F14 | P2 | `app_controller.dart:100-110` | If the keystore write fails, `_secretWrite` falls back to plain SharedPreferences, including the sync token and PIN. This is silent. |
| F15 | P2 | outbox / protocol | The phone sends no `X-App-Version` or `X-Kassa-No` (SYNC_PROTOCOL.md says they are optional). `appVersion = '1.1.1'` is hard-coded and duplicates `pubspec.yaml`. There is no min-version or capability handshake against the server, so contract drift is only caught by hand-written tests. |
| F16 | P3 | device clock | Event `created_at` and product `updated_at` come from the phone clock (UTC). The server resolves master-data conflicts with "newer `updated_at` wins", so a skewed phone clock can win or lose wrongly. |
| F17 | P3 | `core/utils/formatters.dart:daysUntilDate` | Expiry day counts use the device-local "today", not Tashkent. The backend computes `expiry_days` in Asia/Tashkent. |
| F18 | P3 | MaterialApp | No `locale` or localization delegates. `showDatePicker`, copy/paste menus and system dialogs are English. Only 17 Semantics/tooltip uses in the app. |
| F19 | P3 | `api_client.dart:fetchMovements` | Not wrapped in `_guard`. It returns `[]` on any non-200, so a revoked session or expired licence is hidden on this call. The push call still surfaces it. |
| F20 | P3 | `release signing` / `minSdk = flutter.minSdkVersion` | minSdk and targetSdk follow the Flutter default. Do not rely on that for Play Store policy deadlines. |

## Details

### F1 (P1) Shop identity = hash of the session token
`shopIdentity()` hashes `syncToken` (`sync_logic.dart:60`). `_persistOutbox` tags the queue with `currentShopId` the first time an event is written. Login mints a new per-device `bd1.*` token every time (see SYNC_PROTOCOL "Identity and auth"). The phone never calls a refresh endpoint.
- **Scenario:** the owner records 5 intakes offline and taps "Chiqish". The warning says "Yuborilmagan 5 ta amal telefonda qoladi" (`devices_screen.dart:104`). He logs in again with phone and password and gets a new token. `activateShopFromLogin` -> `applyPairingCode`: `shopChanges` is false because `syncToken` was cleared. `queue_decision` is never shown. `syncAll` then hits `outboxIsForeign` and throws "Navbatdagi amallar boshqa do'konga tegishli". Sync is stuck, and the only button is "O'chirish". Pressing it deletes 5 real intakes.
- The same happens after `session_revoked` (`handleSessionRevoked`), which clears the token the same way.
- **Fix (S/M):** the login response already carries `shop_id` (`login_api.dart:157`). Store `outboxShopId` from the server-provided `shop_id` instead of a token hash. For QR pairing, add `shop_id` to the pairing URI or fetch it from `/health` or `/devices` after pairing. Until then, a fallback is to treat an outbox as foreign only when the user has confirmed a shop switch (the `queue_decision` path already exists).

### F2 (P1) Stock edit on an existing product is dropped
`product_form_sheet.dart:121-130` and `:286` pass `stockQty` for any non-measured product, and the "Qoldiq (blok)" and "+ Dona" fields are prefilled and editable (`:807-820`). `upsertProduct` writes the new value into the local `Product` (`stockQty: measured ? ... : stockQty`). It removes `stock_qty` from the event for edits, as protocol v2.1 requires. It never emits `stock_adjust` for an existing product, only for a new one with initial stock.
- **Scenario:** the owner corrects Cola from 38 to 40 dona. The list shows 40. The event is acknowledged, the outbox drains, `fetchProducts` replaces the cache, and the product shows 38 again. No error and no trace.
- **Fix (S):** in `upsertProduct`, when `prev != null && !measured && stockQty != prev.stockQty`, emit `stock_adjust` with `delta_base = stockQty - prev.stockQty` and `reason: 'manual'`. Add a movement line. For measured units, keep the field locked.

### F3 (P1) 4-second full-catalog polling
- `_autoSyncTimer` fires every 4 s (`app_controller.dart:376`). Each cycle does `/health` on LAN (1.5 s timeout) and/or cloud, then, when the outbox is empty, `GET /products?limit=2000` and a full `jsonEncode` of the catalog into prefs (`_persistCatalog`). It also pulls movements and rewrites them.
- It calls `notifyListeners()` twice (start and end). `main.dart` wraps `MaterialApp` in an `AnimatedBuilder` on the controller, so the whole tree rebuilds. `WarehouseScreen.build` runs 4+ `where` passes over all products each time.
- At 2000 products this is roughly 0.5-1 MB down, 0.5-1 MB written to flash, and a full rebuild, every 4 s, per phone, forever. Mobile data and battery drain, and server load grows with shops times phones.
- **Fix (M):**
  - Use a delta endpoint (`/sync/pull?cursor=` exists server-side) or `If-Modified-Since`/ETag on `/products`.
  - Poll every 30-60 s, plus on app resume and after a local mutation.
  - Write the catalog only if it changed.
  - Split state into granular `ValueNotifier`s or Providers so the sync indicator does not rebuild the lists.

### F4 (P1) 2000-product silent cap
`fetchProducts(limit: 2000)` is the only catalog call. There is no pagination and no `more` handling. Products beyond the cap vanish from the cache, so `findExistingByBarcode` misses them. The user then "adds a new product" with a barcode that already exists on the server, and `product_upsert` conflicts by barcode. **Fix (S):** page through the list until the response is short, or fail loudly when `len == limit`.

### F5 (P2) Stocktake on stale expected_qty
`_newStocktakeItem` takes `expectedQty` from the cache (`current.stockQty`) at the first scan. The server applies `counted - expected` (`store.go:~700`, comment about sales during the count). Sales on the kassa between the last catalog pull and the first scan are in neither number.
- **Scenario:** the cache shows 10. The kassa sold 3 and the phone is offline or has not pulled, so the real stock is 7. The owner counts 7, diff = -3, and the server goes from 7 to 4.
- `startStocktake` only triggers a silent sync, and does not wait for it. The cache is also replaced only when the outbox is empty.
- **Fix (S/M):** make the stocktake start require a fresh successful sync, or at least show "oxirgi sinxron N daqiqa oldin". Better, have the server compute `expected` at apply time and take only `counted`.

### F6 (P1) Debug-signed release
`build.gradle.kts:34-36` signs `release` with the debug config. Each machine or CI runner has its own debug keystore, so an APK built on a different machine cannot update an installed one ("App not installed"). A debug-signed APK also cannot go to the Play Store. **Fix (S):** create a release keystore, read it from CI secrets or `key.properties`, and keep one signing key for all builds.

### F7 (P2) SharedPreferences as the outbox
All state is JSON in prefs. `_applyIntakes` persists the catalog, then later the outbox and movements. A crash between the writes loses the event while the user already saw "saved". There is no transaction, and `SharedPreferences` loads everything on the UI isolate at startup. A 2000-product catalog is about 1 MB in one string. **Fix (M/L):** move outbox, catalog and movements to SQLite (`drift` or `sqflite`) with one transaction per mutation (local row change + outbox row). That matches the desktop's outbox pattern in CLAUDE.md. Short term, persist the outbox first and write only changed keys.

### F8 (P2) Logout does not wipe
`_clearShopCredentials` clears the token and URL only. `products`, `movements`, `failedEvents` and `stocktake` stay. A different account can see the old shop's cost prices and stock. If the outbox is non-empty it also blocks the replacement of the catalog (F1). **Fix (S):** on logout or revoke, wipe the cached catalog, movements and stocktake draft. Keep the outbox only if F1 is fixed with real shop ids.

### F9 (P2) PIN
`_pinFailures` and `_pinLockedUntil` are in memory. Kill and reopen the app for 5 more tries, so a 4-digit PIN falls in a few minutes. Lock is manual (`lockApp` is only in Settings). Cold start already asks for the PIN, so the main exposure is a phone left unlocked and backgrounded. **Fix (S):** persist the failure count and lock time, and call `lockApp()` after N minutes in the background (`AppShell` already has a lifecycle observer).

### F10 (P2) Barcode generator wraps
`'200${(epochMs % 1e9)...}'` repeats every ~11.6 days, has no EAN check digit, and two phones can generate the same value in the same millisecond. In `upsertProduct`, a barcode match with `id == null` silently updates the existing product (`existingIdx = indexWhere(barcode)`). **Fix (S):** use a random 12-digit number with a check digit and ask the cache and server for a collision. Never merge into an existing product on an implicit barcode match without the user confirming. `_duplicateMatch` in the form helps for typed barcodes only.

### F11-F12 (P2) Scan and stocktake parity
- `parseScannerCode` returns `ean = gtin14.substring(1)` when `gtin14` starts with '0'. For EAN-8 (`000000` + 8 digits) and UPC-A (`00` + 12) the barcode is not the stored one, and `findProductByScannedCode` misses. `gtinCandidates` in `stocktake_code.dart` solves it for stocktake only. Share one parser.
- `finishStocktake` clamps local stock to 0, but the server and desktop do not (protocol v2.1). The phone then shows 0 where the server has a negative number until the next catalog pull.

### F13-F14 (P2) Platform config
- No `network_security_config.xml` and no `allowBackup="false"`. The Dart code correctly refuses `http://` to public hosts (`_secureBase`, `login_api.dart`, `pairing_parser.dart`), which makes the manifest flag defence in depth, not an active hole. Still, set `cleartextTrafficPermitted` to only RFC1918 ranges (it cannot express CIDR in the XML, so at least `domain-config` for the LAN hosts or a debug-only override) and set `allowBackup=false` and `fullBackupContent` excludes.
- `_secretWrite` falls back to prefs on any keystore error and does not tell the user. Log it or surface it once.

### F15-F17 (P2/P3) Contracts and time
- Payloads are hand-built `Map`s in `app_controller_catalog.dart`, `app_controller_stocktake.dart`, `intake_math.dart` and `stocktake.dart`. Field names match docs/SYNC_PROTOCOL.md today (checked: `product_upsert` without `stock_qty` for edits, `stock_adjust`, `stock_intake` incl. `expiry_date`, `writeoff`, `inventory_audit`). Nothing enforces this. Drift would show up first as server `rejected_ids`, which the app only counts and shows as "N ta amal rad etildi". It stores no reason, so rejects cannot be diagnosed (`FailedSyncEvent` has no payload and no reason).
- No app version header, no server `min_app_version`, no `Accept-Version`. An old server that lacks `unit` or `expiry_*` is tolerated by the parsers (good), but an old app against a new server has no kill switch.
- Clock: see F16/F17. Tashkent display is a fixed +5 h, which is right because there is no DST. The device-local "today" in `daysUntilDate` is the only inconsistency.

## Solid (do not touch)
- Outbox semantics: ids are the idempotency key, only ids the server acknowledged leave the queue, `handledNothing` keeps everything and backs off, rejected ids go to a bounded failure list so the queue cannot stall on a bad event, and the catalog is replaced only when the outbox is empty (double-checked after the await).
- Receipt intake is idempotent through `in-<intakeId>` movement ids, and a stocktake draft that was already queued is dropped on load.
- All validation happens before any state change in `_applyIntakes`.
- Money and quantities are integers. Measured units use thousandths with `weighedValueUzs` round-half-away, matching the protocol, and `calcIntake` has per-pack and per-unit pricing with a paid <= total check.
- Credentials go only to hosts the user confirmed (`_trustedHosts`). Pairing a new host never inherits the old token. The queue-decision guard exists for token switches. LAN discovery never auto-repoints.
- Per-route re-pair flags (cloud 401 does not stop LAN), exponential backoff with jitter, and `session_revoked` handling that clears credentials with a login notice.
- Scanner lifecycle handling (pause and resume, torch errors, manual entry, HID fallback), restricted barcode formats, and a debounce through `_handled`.
- Tashkent time display for events, and test coverage of sync robustness, units, shifts, device sessions and AI receipts. CI runs `flutter analyze` and `flutter test`.

## Suggested fix order
1. F1 (stable shop id; do this together with F8): small and removes a real data-loss path.
2. F2 (emit `stock_adjust` on manual stock edits): small and silent-loss.
3. F6 (real release signing) before the next distributed build.
4. F4 (pagination or loud failure), F3 (poll interval + changed-only writes + ETag or delta), F5 (fresh sync before stocktake).
5. F9, F10, F11, F12 (small hardening).
6. F7 (SQLite outbox) as a planned refactor, together with the state split that stops rebuilding `MaterialApp` on every sync tick.
7. F13-F20 as polish: network security config, backup flags, version header and min-version handshake, rejection reasons, locale delegates.
