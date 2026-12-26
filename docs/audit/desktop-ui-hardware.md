# Audit: desktop-ui-hardware (Rust + Slint UI, hardware, updater, diagnostics)

Scope read: `desktop/src/main.rs`, `app_state.rs`, `callbacks/*`, `view/*`, `timers.rs`, `bootstrap.rs`, `hardware/*`, `updater.rs`, `diagnostics.rs`, `responsive.rs`, and the Slint UI (`ui/main.slint` plus the kassa, receipt, shift and theme files). Read-only: no builds or tests were run. Every finding below was checked against the surrounding code.

## Summary

The Rust side is disciplined. I found no `unwrap()` or `expect()` in runtime paths: every hit was in `#[test]` code or in `build.rs`. Every callback declared in `main.slint` has a Rust handler. Network and printer work mostly runs off the UI thread. Cost, profit and supplier data are gated in Rust, not only hidden in Slint.

The real risks are in the seams between the UI, the printer, and the multi-kassa sync:

1. **Double-tap sells the wrong receipt.** A double tap on the checkout button, or a held F12 key, sells the next held receipt as exact cash.
2. **Stale change card.** The big "QAYTIM BERING" (give change) card is never cleared. It reappears for later customers and for the next cashier. In dark mode its text is nearly invisible (about 2:1 contrast).
3. **Silent cart rewrites at 3 kassas.** Every remote sale pulled from another kassa re-runs the full UI refresh on this till and silently rewrites the open cart.
4. **No rollback after an update.** The updater's rollback file is deleted by the new version at its very first line of `main()`. There is no signature check and no health check.
5. **Printer success is not real.** Printer success means only "the OS accepted the bytes". In the USB-direct shop, the fallback to the Windows queue reports success into a queue known to be a black hole. The outcome slot is not tied to a print job.
6. **One shared SQLite connection** behind one `Mutex`. If a thread panics while holding it, the lock is poisoned and every DB call returns `DbError::Lock` until restart.

`main.slint` is a 2077-line god-file (492 properties, 188 callbacks, about 12 hand-mirrored modal states). `AppState` is a 45-field bag behind one `RefCell` that is held across DB work and UI refresh. Both are workable today but will not scale (see A1 and A2).

## Findings

| ID | Sev | Area | One line |
|---|---|---|---|
| F1 | P1 | checkout | Double-tap or F12 auto-repeat on checkout or one-tap pay sells the next held receipt |
| F2 | P1 | kassa UI | "QAYTIM BERING" card is never cleared, is unreadable in dark mode, and is hidden when a held cart becomes active |
| F3 | P1 | multi-kassa | Every remote sale pulled in causes a full refresh, a toast, and a silent cart rewrite on this till |
| F4 | P1 | updater | Rollback copy is deleted on the new exe's first line of `main()`; no signature, no health check, no single-instance guard |
| F5 | P1 | architecture | Shared `Mutex<Connection>`: poison makes the POS permanently DB-dead, and UI-thread calls can freeze behind sync or HTTP |
| F6 | P2 | printer | "Printed" means "the OS accepted the bytes"; the USB-to-spooler fallback lies; paper-out and door-open are not detected |
| F7 | P2 | printer | Print outcome slot is not job-keyed; concurrent prints cross-report; failures show as non-error toasts; no timeout |
| F8 | P2 | printer | Label printing (tags) blocks the UI thread, and receipts and labels share one `printer_name` |
| F9 | P2 | printer/fiscal | Print thread fiscalizes before printing; TSPL mode drops the fiscal QR |
| F10 | P2 | auth | Auto-lock leaves a half-authenticated session; the idle clock is callback-driven and incomplete |
| F11 | P2 | shift | Z-close runs `VACUUM INTO` on the UI thread and then hides the Z result by signing out |
| F12 | P2 | data | Kirim draft batch and some form state live only in memory |
| F13 | P2 | scanner | Scan buffer is capped at 64 bytes and rejects Ctrl+] (GS), so GS1 DataMatrix codes break on the no-focus path |
| F14 | P2 | perf | Win32 COM keyboard probe every 250 ms on the UI thread; per-refresh `persist_carts`; `refresh_kpis_only` loads every product |
| F15 | P2 | touch UI | 38 px qty buttons, 20 px Dona/Blok toggle, 141 text runs under 12 px |
| F16 | P2 | data | Held carts are persisted on every UI refresh, not atomically with the sale |
| F17 | P2 | hardware | Scanner "online" is hard-coded true; printer health is only the spooler flag |
| F18 | P3 | misc | Dead code, leaks, missing guards (list below) |
| A1 | arch | `main.slint` | 2077 lines, 492 properties, 188 callbacks; two dead `if false:` components |
| A2 | arch | `AppState` | 45 fields, one `RefCell`, held across DB and UI work; Rust and Slint hold duplicate modal state |

## Details

### F1 [P1] Double-tap on checkout sells the next held receipt
- Files: `callbacks/checkout.rs:12-165`, `callbacks/cart.rs:700-733` (`pay_cash_now` / `pay_card_now`), `app_state.rs:165-175`, `ui/main.slint:900-930` (F12 hotkey).
- What is wrong: `on_checkout_clicked` has no re-entry or debounce guard. After a successful sale, `finish_active_cart()` removes the paid cart and makes the next held cart the active one. The code then calls `reset_pay_inputs`. Cash is "auto/exact", so the next click is a valid checkout of a different customer's cart. The same applies to the one-tap "Naqd" and "Karta" buttons (`cart.rs:731` invokes checkout directly).
- Scenario: Cashier has receipt 1 (paid) and receipt 2 on hold. They double-tap "To'lov" (or the F12 key auto-repeats). Sale 1 completes and receipt 2 becomes active. The second event, already queued, sells receipt 2 as exact cash with no confirmation. The customer is still shopping, and the receipt prints. A card tap does the same with the card amount, so card money would never be taken.
- Fix (S): add a "sale in progress" cool-down in `AppState` (for example `last_sale_at: Instant`, ignoring checkout for about 800 ms). Also require a physical tap after a sale before a held cart may be paid, for example by disabling the pay buttons while `done_amount != ""`. Ignore F12 repeats (check `event.repeat`).

### F2 [P1] The change card is stale, unreadable in dark mode, and hidden with held carts
- Files: `ui/screens/kassa_screen.slint:154-175`, `callbacks/checkout.rs:123-139`, `ui/theme.slint:410`.
- What is wrong, three problems:
  - **(a) Never cleared.** `done-amount` is set only at `checkout.rs:124` and is never cleared (no `set_done_amount("")` anywhere). The card shows whenever `cart-items.length == 0 && done-amount != ""`. After the first sale of the session, any empty cart shows the previous customer's "QAYTIM BERING 15 000". This happens after Bekor, after removing the last line, after switching to an empty slot, and after a new cashier signs in (`sign_out` clears the discount but not the done-* properties). The real "Savat bo'sh" empty state can never appear again. Its own caption says "this record disappears" on the next scan, but the card reappears whenever the cart is empty again.
  - **(b) Dark mode.** The text colour is hard-coded `#065F46` on `Theme.k-green-soft`, which is `#0B261D` in dark mode. That is roughly 2:1 contrast on the 72 px change amount, the single most important number at the till. The selected quick-cash chip (`kassa_screen.slint:590`) has the same colour on the same background.
  - **(c) Hidden with held carts.** If a held cart becomes active after the sale, `cart-items.length != 0` and the card is not drawn. The change appears only in a 2.5 s toast, so the cashier never sees how much to give back.
- Scenario: Customer A pays 100 000 for a 85 000 receipt. A held receipt exists, so the change card is hidden and the toast vanishes. The cashier forgets the change. Or, at end of day, the screen says "QAYTIM BERING 15 000" over an empty cart and confuses the next customer.
- Fix (S/M): clear `done-*` on the first cart mutation, on `new_cart`, `cancel_check`, `sign_out` and `enter_session`. Show the change amount in a persistent strip above the cart, independent of the cart contents. Use theme colours (`Theme.k-text` and a dark-mode green) instead of `#065F46`.

### F3 [P1 at 3 kassas] Remote sales rewrite the open cart and cause a refresh storm
- Files: `timers.rs:125-140`, `view/refresh.rs:100-198` and `234-244`, `cart_logic.rs:5-60`, `sync/worker.rs:366`.
- What is wrong: `pull_remote_events` returns true whenever another kassa or phone's event is applied, and that bumps `catalog_revision`. The 250 ms timer then runs, on the UI thread: `sync_carts_with_live_db` (the `adjusted` result is discarded with `let _ =`), `refresh_cart_ui`, `refresh_products_and_kpis` (which loads all products for the dead-stock count), `refresh_analytics_and_suppliers`, `refresh_recent_intakes`, and a generic toast "Ombor Mobil/Serverdan yangilandi".
- Scenario with 3 kassas: any sale on kassa B or C causes kassa A's UI to stutter. Kassa A's cart lines are silently shrunk or removed to the live stock, and prices are silently swapped (`line.product = live_prod`), while A's cashier is quoting a total. The generic toast does not say a line was cut. At a few sales a minute across 3 kassas, this runs every 10 s and also spams the toast.
- Fix (M): diff by event type. Refresh only what changed, and never rewrite the active cart outside `switch_to_kassa` and checkout. If a line is affected, mark it (amber "qoldiq o'zgardi") and let `complete_sale` be the enforcer. Debounce the refresh. Do not show a toast for remote sales of other kassas.

### F4 [P1] Updater: rollback is destroyed on boot; no signature, no health check
- Files: `main.rs:67` (`cleanup_previous_update()` is the first call in `main()`), `updater.rs:99-109`, `355-370`, `callbacks/updates.rs`.
- What is wrong:
  - **(a) Rollback destroyed.** The update renames the running exe to `BariBiz_old.exe`, moves the new one into place, and spawns it. The new process's first action (`cleanup_previous_update`) deletes `BariBiz_old.exe`. If the new version crashes on start (bad migration, missing DLL, config panic), there is no rollback copy. The monoblok is bricked until someone with remote access re-installs. The `rename` rollback in `updater.rs:363` only covers the rename itself, not the new binary's health.
  - **(b) No signature.** Integrity is the SHA-256 from the same source as the binary: the Go manifest, or a GitHub release `.sha256` asset. Whoever controls the server or the release can push any exe to every till. The license module already has signing infrastructure that is not used here. The GitHub repo is hard-coded to `Vafoyev/BARBIR_Project` (not the git user's repo).
  - **(c) No health check.** The updater does not wait to see whether the new process stays alive. `std::process::Command::spawn` starts the new process while the old one is still alive, and the old one hides its window afterwards. There is no single-instance guard anywhere (no `CreateMutex`, grep confirmed). Both processes briefly hold the DB, the local HTTP server port 8080, and the sync workers.
  - **(d) Smaller points.** The download timeout is 120 s for the whole body, and the body is buffered in memory. The pill can be pressed mid-sale: held carts survive in the DB, but the Kirim draft is lost (F12).
- Fix (M): rename the old exe `BariBiz_prev.exe` and delete it only after the new version has run OK for about 60 s and written a "boot_ok" marker. On boot, if a marker from the previous boot is missing, swap `_prev` back. Add an Ed25519 signature over the sha256 (reuse the license key infrastructure). Add a single-instance mutex. Exit the old process first (launch the new one from a small relauncher, or use `DETACHED_PROCESS` and wait for the old PID). Refuse to install while a cart is non-empty or while a Kirim draft exists.

### F5 [P1, cross-area] One shared SQLite connection: poison and stall
- File: `db/mod.rs:275-281` (`with_conn` does `self.conn.lock().map_err(|_| DbError::Lock)`); `main.rs:174-226` shares the same `Database` clone with the UI, health thread, tokio runtime, HTTP server, fiscal retry, print threads and license manager.
- What is wrong:
  - **Poison.** If any thread panics while a `with_conn` guard is held, the mutex is poisoned. Every later call from every thread (sale, shift, sync) returns `DbError::Lock`. The process is alive but cannot sell, and nothing tells the cashier why. There is no `into_inner()` recovery and no watchdog restart.
  - **Stall.** Most UI handlers call the DB directly on the UI thread. A long sync merge, local-HTTP export or backup elsewhere holds the same mutex, so the UI freezes with no spinner. `busy_timeout=5000` does not help because it is one connection.
- Scenario: A panic from indexing in a sync merge closure (the project forbids this but the DB and sync layers are another auditor's scope) leaves all kassa operations dead mid-day.
- Fix (M/L): recover from poison (`unwrap_or_else(|e| e.into_inner())`) or use `parking_lot::Mutex`. Better: a small pool, one writer for sales and one read connection for the UI. Add a relaunch-on-fatal supervisor so a poisoned process restarts itself.

### F6 [P2] Printer success is not real success
- Files: `hardware/printer.rs:470-519`, `536-541`, `709-733`.
- What is wrong:
  - **Fallback lies.** In USB-direct mode (opt-in for shops where the queue "accepts jobs but nothing prints", per project memory), a failure of `send_raw_usb_direct` falls back to `send_raw_windows`. That succeeds into the black-hole queue and returns `sent_to_hardware: true`. The cashier sees "XPRINTERDAN CHIQDI" for a receipt that never printed. A chunked partial USB write followed by the fallback can also print twice.
  - **Spooler means "queued".** `sent_to_hardware` means only that `WritePrinter` accepted the bytes. If the printer is powered off, the job is queued and every receipt prints in a burst when it returns. The cashier reprints in the meantime, so customers get duplicate receipts.
  - **Mask misses common faults.** `OFFLINE_STATUS_MASK` is `ERROR | OFFLINE | NOT_AVAILABLE`. It misses `PAPER_OUT` (0x10), `PAPER_JAM` (0x8), `DOOR_OPEN` (0x400000) and `PAPER_PROBLEM`, which are the common real faults.
  - **No job tracking.** There is no job status check after `EndDocPrinter`.
- Fix (M): in direct mode, never fall back silently. Return `fallback_used`, and show amber "USB ishlamadi, navbatga yuborildi, chek chiqmasligi mumkin". After a spooler job, poll `GetJob` or `EnumJobs` for about 3 s for `JOB_STATUS_ERROR / PAPER_OUT / OFFLINE` and report that. Add the missing status bits to the mask. Add a visible "Oxirgi chek chiqmadi, qayta chop" action.

### F7 [P2] Print outcome slot is not job-keyed; failure UX is weak
- File: `view/receipt.rs:137-204` and `331-383` (shared `pending_print_outcome`, one `receipt_timer`).
- What is wrong:
  - A new print resets the one slot. Two prints in flight (a quick second sale with auto-print, or the "Qayta chop etish" button in `ReceiptFullModal`, which is not gated on `print-state != 1`) both write to the slot. The second print's UI consumes the first print's result. If the second failed, the UI says OK.
  - The timer polls forever if a print thread dies, because there is no timeout. The status chip stays "CHEK CHIQYAPTI..." and the dock's "Chop" button stays hidden.
  - A failed print shows `set_toast_is_error(false)` (`receipt.rs:165` and `357`), a neutral 2.5 s toast, plus an amber chip "SAQLANDI (OFLAYN)". At a busy kassa it goes unnoticed.
  - In USB-direct mode two concurrent threads can interleave raw writes into one garbled receipt.
- Fix (S/M): put a job id on the outcome (`Arc<Mutex<HashMap<id, outcome>>>`) or serialize prints through one printer worker thread with a queue. Add a 20 s timeout, make failures an error toast, and keep a persistent red "CHEK CHIQMADI. Qayta chop etish" strip until acknowledged.

### F8 [P2] Label printing blocks the UI; one printer for receipts and labels
- Files: `callbacks/tags.rs:185-228`, `callbacks/ombor.rs:38`; setting `printer_name`.
- What is wrong: `tags_print`, `tags_print_test` and `print_label` call `send_raw_to_printer` synchronously on the UI thread while holding the `AppState` `borrow_mut`. A jammed spooler or a blocking `WriteFile` freezes the app (and the sale screen if it is the same till). Also, tags (TSPL) and receipts use the single `printer_name`. A shop with an ESC/POS receipt printer plus a separate label printer cannot print both. Labels go to the receipt printer as garbage.
- Fix (S): move these into the print worker from F7. Add a separate `label_printer_name`.

### F9 [P2] Fiscal blocks printing; TSPL mode drops the fiscal QR
- Files: `view/receipt.rs:179-186`, `hardware/tspl_receipt.rs` (GS ( k handler skips QR).
- What is wrong: the print thread calls `fiscal::register_sale` before building and sending bytes. The providers are mocks today, but with a real provider and a slow network the receipt is delayed by the provider timeout (the fiscal queue has no timeout of its own that I could find). In `printer_language=tspl` shops, the converter skips the QR block, so a fiscal receipt has no QR, which is non-compliant once fiscal mode is on.
- Fix (S/M): print first without the fiscal block when the provider is not ready in under 2 s, queue "fiscal part" for later. For TSPL, render the QR with the TSPL `QRCODE` command.

### F10 [P2] Auto-lock is not the same as sign-out
- Files: `timers.rs:150-162` versus `callbacks/auth.rs` `on_switch_to_kassa` (sign-out path) and `callbacks/shift.rs:19-27, 54-85`.
- What is wrong:
  - **Half-authenticated owner session.** An owner or clerk who signed in with their PIN is `current_staff` with `ombor_actor` set. After 5 idle minutes the timer only flips `is_ombor=false`, so the screen turns into Kassa while the owner is still signed in. The owner has no shift, so every checkout says "Smena ochiq emas" and the shift modal is empty. The next person has to find "Lock" in the menu. `ombor_actor`, `is_owner_session` and `active_role_text` are not cleared, so a cashier's Kassa shows "Do'kon egasi" until Ombor is re-entered.
  - **Idle clock is callback-driven.** `last_activity` is touched by about 130 hand-placed `touch_activity()` calls. `receipt_cfg.rs` and `updates.rs` have none, and `staffmgmt.rs` has 1 of about 20 handlers. A long form in Settings or Xodimlar (typing with the physical keyboard, no callback) can lock after 5 minutes. The lock closes `intake_modal_open` but leaves `product_form_open` and the Kirim draft.
- Fix (S): make auto-lock call the same path as the manual lock (`sign_out` for non-cashiers). Touch activity from one global pointer and key event (a root `TouchArea`/`FocusScope` event) rather than per-callback.

### F11 [P2] Z-close: UI-thread backup and a hidden result
- Files: `callbacks/shift.rs:80-87`, `callbacks/checkout.rs:219-247`, `db/maintenance.rs:7-19`.
- What is wrong: `finish_closed_shift` runs `backup_database` (`VACUUM INTO` and `maintenance_optimize`) synchronously on the UI thread. It takes seconds after a year of data and blocks the shared connection. Then `sign_out` runs immediately and sets `receipt_modal_open(false)`, so the cashier never sees the Z report preview. If the printer is off, the "SAQLANDI (OFLAYN)" toast lands on the login screen. Backups also live in the same data directory and the same disk as the DB (7 kept).
- Fix (S): run the backup on a worker thread. Show the Z result (and print status) before signing out, with an explicit "Chiqish" button. Copy backups to a second location (USB or a cloud upload).

### F12 [P2] Unsaved work lives only in memory
- Files: `app_state.rs:93` (`kirim_batch`), `tag_selection`, `kirim` form properties, F10, F4.
- What is wrong: the "partiya" typed in Kirim (maybe 50 lines) is written only on "KIRIMNI SAQLASH". Auto-lock, an update, a crash or a power cut loses it. Cart holds are persisted, but the Kirim draft is not.
- Fix (S/M): persist the draft (a `kirim_draft` table or JSON setting) on each line add. Block the update and the lock while a draft exists.

### F13 [P2] Scanner capture breaks long DataMatrix codes
- Files: `callbacks/shift.rs:200-228` (`if st.scan_buf.len() < 64`), `ui/main.slint:930-940` (`!event.modifiers.control`).
- What is wrong: on the no-focus capture path, the buffer stops growing at 64 bytes, but Asl Belgisi GS1 DataMatrix codes (`01..21..91..92..`) are typically 83 to 130 characters. The tail is silently dropped, `parse_scanner_input` gets a truncated code, and the wrong `marking_code` is stored in `sold_markings`. Scanners that send GS as Ctrl+] are rejected by the `!control` check, so GS is dropped. The path through a focused search field does not have this limit.
- Scenario: the cashier taps away from the search box, scans a marked drink, and the marking code is cut at 64 chars. The sale goes through, but the code in `sold_markings` can never match the real code.
- Fix (S): raise the cap to about 256, accept Ctrl+] and map it to `\x1d`, and reject (toast) a marked scan whose code is shorter than 20 characters.

### F14 [P2] Per-tick and per-refresh work on the UI thread
- Files: `timers.rs:65-70` calls `get_windows_touch_keyboard_height_px()` every 250 ms, which does `CoInitializeEx` and `CoCreateInstance(FrameworkInputPane)` plus `Location()` (a cross-process COM call) up to 4 times a second (`hardware/keyboard.rs:290-330`); `view/refresh.rs:190` (`persist_carts` is called from every `refresh_cart_ui`, which includes each keypad digit and discount edit, and does `current_shift()` plus a rewrite of all held carts); `view/refresh.rs:234-244` (`search_products("", All, None, 100_000)` per refresh just to count dead stock).
- What is wrong: if `TextInputHost` hangs, the cross-process call can stall the UI. A year of data (thousands of SKUs) makes every post-sale refresh heavier. `devices.rs:243-262` also calls `effective_sync_token()` (DB) every second.
- Fix (S): probe the OS keyboard only while the keyboard is open (or on a `keyboard_open` change) and on a worker thread. Persist carts only on cart mutations. Compute the dead-stock count in SQL.

### F15 [P2] Touch target sizes and small text
- Files: `ui/screens/kassa_screen.slint:243` (Dona/Blok pack toggle: 86x20 px), `:278-292` (qty +/-: 38x38), `components/receipt_preview.slint:285-308` ("To'liq" and "Chop": 28 px high), and 141 text runs with `font-size` under 12 px.
- What is wrong: the spec says 40 to 48 px minimum. The Dona/Blok toggle is the key action for pack sales and is a 20 px sliver on a wet-hand touchscreen. The 38 px qty buttons are close to the limit.
- Fix (S): enlarge the toggle to 40 px height (separate Dona and Blok buttons), and the +/- buttons to 44 px. Raise the minimum text to 12 px for anything the cashier must read.

### F16 [P2] Held carts are not persisted atomically with the sale
- Files: `view/refresh.rs:56-75`, `callbacks/checkout.rs:152-158`.
- What is wrong: `complete_sale` commits, then `finish_active_cart()` and `refresh_cart_ui` persist the carts in a second DB call. A crash or power cut between the two leaves the sold cart in the held-carts table. After restart it reappears as an unsold receipt. The cashier cannot tell it was already paid (the done card is gone), so goods are sold again.
- Fix (S): delete the held cart in the same transaction as `complete_sale`, or mark held carts as consumed by `sale_id`.

### F17 [P2] Hardware status is partly fake
- File: `main.rs:172-188`.
- What is wrong: `scanner_online` is hard-coded `true` (and `list_serial_scanner_ports()` is called every 15 s and discarded). The printer light is only the spooler flag (F6). In USB-direct shops it is `usb_printer_present()`, which opens the device handle every 15 s while a print may be writing.
- Fix (S): drop the scanner indicator, or tie it to "last keystroke burst seen". Do not open the USB device from the health thread while a print is in flight.

### F18 [P3] Smaller items
- `refund_authorized_until` (`app_state.rs:132`) is never set. The branch in `checkout.rs:273-276` is dead code. Remove it or document it.
- Three scoped components are dead code: `if false: Sidebar` and `if false: topbar := Topbar` in `main.slint` (about 750 lines of `.slint`) are compiled in.
- No `close_requested` handler: Alt+F4 or an accidental close exits the POS mid-shift.
- Reprints are identical to originals (no "NUSXA" / copy marker), which opens a refund-fraud path.
- The assistant timer is `std::mem::forget`-ed once per question, and if its worker panics the spinner stays on forever (`callbacks/assistant.rs:95-132`).
- The Ombor product list loads at most 200 rows (`refresh_products_only`, limit 200) and gives no "showing 200 of N" hint.
- Keypad amount cap is 9 digits (999 999 999), which is below possible large wholesale carts; a total over the cap makes "Naqd yetmaydi".
- `on_pin_cancelled` uses `try_borrow_mut` and silently skips cleanup if a borrow is active.
- Role gating is UI-only: callbacks like `delete_product` or `save_product` do not check `is_ombor` or the role in Rust. Only staff management and the assistant check `ombor_owner()`. Defence in depth is missing.
- The frameless/kiosk styling is applied once (`window_styled_once`), so an Explorer restart or a display change can restore the title bar. Alt+F4 and the Windows key remain available.

## Architecture

### A1. `main.slint` is a god-file
2077 lines, 492 properties and 188 top-level callbacks in the root window, wired one by one into about 30 screens and modals. Every new feature adds properties here and in `callbacks/*.rs`. Examples of the cost: `refresh_cart_ui` sets about 30 properties by hand; the modal states for refund, shift, cashop, weight, calendar, license, PIN and mixed payment are each mirrored in Rust and Slint. `Theme`, `ReceiptCfg` and `DevicesState` already show the better pattern: globals with their own callbacks. At 10 shops and a growing feature set this will make every change touch the 2000-line file and slow Slint compile times. Suggested direction: move each screen's state into a global (`KassaState`, `ShiftState`, `RefundState`, ...) so `main.slint` becomes layout and routing only, and delete the dead `if false:` components.

### A2. `AppState` is a coarse bag behind one `RefCell`
45 fields mix domain state (carts, shift), per-modal drafts (`cashop_*`, `refund_draft`, `weight_target`, `shift_cash_digits`, `pin_buffer`, `auth_pin_*`), hardware flags and scan buffers. Each callback does `borrow_mut()` for its whole body, including DB calls, printing and the full UI refresh. This is safe today only because nothing re-enters (I checked: `invoke_*` is called only after the borrow ends, there are no `changed` handlers that call Rust, and async paths use `try_borrow`). It is fragile: one new `invoke_*` inside a handler becomes a runtime `BorrowMutError` panic, which the stability rule forbids. The desync class is real: PIN digits are held in Rust but `pin_length` in Slint; payment inputs in Slint properties while the cart is in Rust; `sign_out` clears some but not all (F2). Suggested direction: split into `Session`, `CartState`, `ModalDrafts` and `HwState`, keep the borrow short (read, release, DB, borrow again to write), and reset by one `reset_ui_for_new_session()` that is the only place that clears per-person state.

## Solid parts (do not touch)

- No `unwrap()`/`expect()` in runtime paths of `src/` outside tests. The scanner and ESC/POS parsers use `get()` and `unwrap_or`. The TSPL converter bounds-checks all reads.
- Every callback declared in `main.slint` has a handler. There are no dead controls at the root. Async results return via `invoke_from_event_loop` with `Weak` upgrades.
- Cost price, margin, profit and supplier fields are filtered in Rust (`show_cost = is_ombor && is_owner_session`), not only hidden in Slint.
- TSPL injection is closed (`tspl_text` strips quotes and backslashes; tests exist). Drawer kick happens once per multi-copy receipt and never on X/Z reports.
- Updater checks: SHA-256 is mandatory, the download host must equal the sync host (so the bearer token never leaves it), downloads under 1 MB are rejected, and the rename step has a local rollback.
- Panic hook writes the crash locally first (offline), later imported into `crash_logs`. Operational errors also reach the same table.
- PIN flow: lockout (`pin_lock_remaining_secs`), refund needs the owner PIN per refund (no time window), the PIN buffer is cleared on cancel and sign-out.
- Weight-dialog keystroke guard (`weight_guard`) and the scan-speed heuristic (`scan_looks_like_scanner`) are well thought out and unit-tested.
- `responsive::apply` and the `rcWork` frameless sizing keep the 1024x768 canvas without covering the Windows touch keyboard.

## Suggested fix order

1. F1 (checkout debounce): S, stops wrong-customer sales. Do this first.
2. F2 (done card clear, dark-mode colours, persistent strip): S.
3. F3 (stop cart rewrites and refresh storms on remote events): M, needed before the second kassa.
4. F4 (keep the rollback copy until the new version proves itself; single-instance mutex): M, before the next OTA.
5. F7 and F6 (print worker with job ids; real status and honest fallback): M.
6. F5 (poison recovery and relaunch supervisor): M.
7. F10 and F12 (auto-lock via sign-out; persist the Kirim draft): S/M.
8. F13, F11, F16, F8, F14, F15: S each.
9. A1 and A2 as a gradual refactor: move state into Slint globals as screens are touched.
10. F18 items as cleanup.
