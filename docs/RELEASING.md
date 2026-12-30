# Releasing the till (BariBiz.exe)

## 1. Version

The till has one version, in three places that CI keeps equal (job `version-check`):

1. `desktop/Cargo.toml` `version = "x.y.z"`
2. `desktop/Cargo.lock`, the `baribr-pos` entry (cargo rewrites it; with `--locked` a mismatch fails the build, so commit it)
3. `installer/BariBiz.iss` `#define MyAppVersion "x.y.z"`

`desktop/build.rs` also embeds the git short sha (`unknown` when there is no `.git`) and the build date. The app shows
`v1.1.0 (abc1234)` (`diagnostics::app_version_text()`) and sends the same text as `X-App-Version`.
The updater offers an update only when the published version is greater than the running `CARGO_PKG_VERSION`.

## 2. Release steps

1. Bump the three version places, add a `CHANGELOG.md` entry, merge to `main` with green CI.
2. Tag: `git tag vX.Y.Z && git push origin vX.Y.Z`.
3. Actions tab, workflow `CI`, "Run workflow" on the tag (job `windows-exe` builds the optimized exe).
   Download the artifact `BariBiz-windows`: `BariBiz.exe`, `BariBiz.exe.sha256` and, if signing is set up, `BariBiz.exe.sig`.
4. Publish. Either or both:
   - **GitHub Release** `vX.Y.Z`: attach `BariBiz.exe`, `BariBiz.exe.sha256` and `BariBiz.exe.sig`. Tills fall back to it
     when the server has no newer build.
   - **Own server** (preferred, tills check it first): copy `BariBiz.exe` into the server `UPDATES_DIR` and write
     `UPDATES_DIR/latest.json`:
     `{"version":"X.Y.Z","download_url":"BariBiz.exe","sha256":"<hex>","signature":"<contents of BariBiz.exe.sig>","changelog":"..."}`
     (`signature` may also come from the env var `POS_UPDATE_SIGNATURE` next to `POS_LATEST_VERSION`, `POS_UPDATE_URL`, `POS_UPDATE_SHA256`).
5. Installer for new shops: the same CI run (job `windows-exe`; also `EXE (fast)`) builds it with Inno Setup
   (`scripts/build_installer.ps1`) and uploads the artifact `BariBiz-Setup`: `BariBiz-Setup-X.Y.Z.exe`, its `.sha256` and
   `BariBiz-Setup.json`. Publish it on the website (`docs/ops/README.md`, "Kassa installer on baribiz.uz").
6. Verify on one till first: the update banner, the swap, and that the app runs. Then the rest update themselves.

## Installer (installer/BariBiz.iss)

- Per-user install, no administrator rights: program in `%LOCALAPPDATA%\BariBiz\app\BariBiz.exe`, data in
  `%LOCALAPPDATA%\BariBiz\` (database, `backups\`). The in-app updater swaps the exe in place, so updated tills and
  installer-made tills stay identical. Do not change `AppId`: an upgrade finds the old install by it.
- Installing over an existing install (any version) closes the running kassa (`taskkill`, then forced) and keeps the data.
  The optional task "toza bazadan boshlash" moves the old database aside as `baribiz.db.eski-<time>` (never deletes it).
- Uninstall removes the program, shortcuts and the updater's leftovers in `app\`. The data folder is deleted only when the
  user answers "Ha" to "Ma'lumotlarni ham o'chirish?" (default "Yo'q") and then confirms a second warning; a silent
  uninstall always keeps it.
- Tasks: desktop shortcut (on), "Windows bilan birga ishga tushirish" (off, Startup folder shortcut), Xprinter driver
  (only when `installer/drivers/XprinterDriver.exe` is present at build time).
- Texts are Uzbek (Latin) via `[Messages]`/`[CustomMessages]`; Inno Setup has no Uzbek translation, the remaining rare
  dialogs are English.
- **Not code-signed.** Windows SmartScreen shows "Windows protected your PC"; the user clicks "More info" / "Подробнее",
  then "Run anyway" ("Baribir ishga tushirish"). The website page `/yuklab-olish` explains this. Removing the warning needs
  an Authenticode code-signing certificate (OV, or EV for immediate SmartScreen reputation), then `SignTool=` in the
  `.iss` plus `signtool sign` of `BariBiz.exe` in CI with the certificate kept in a repository secret.

## 3. How a till updates and rolls back

1. Download, SHA-256 check, signature check (when a public key is compiled in), database backup (`backups/`), then the swap.
2. The running exe becomes `BariBiz_prev.exe` (kept until the next update), the new one becomes `BariBiz.exe`, and
   `update_marker.json` is written next to it.
3. At every start, `startup_update_check()` looks at the marker. If the new version was started 4 times with less than 3 minutes
   between starts (a crash loop) the previous exe is restored automatically, the failed one is kept as `BariBiz_bad.exe`, and the old
   version is started.
4. After the new version has run 10 minutes the marker, `BariBiz_old.exe` and `BariBiz_bad.exe` are removed. `BariBiz_prev.exe` stays,
   so the owner can also swap back by hand (rename).
5. `updater::update_allowed(cart_lines, checkout_in_progress)` tells the UI whether an update may start (not with an open receipt or a
   payment in progress).

The update never touches `baribiz.db`.

## NEEDS DECISION (owner steps): signed updates

Today the digest comes from the same place as the exe, so it proves integrity but not authenticity. The code to verify an Ed25519
signature is in place and stays OFF until a public key is compiled in. Steps (once, on a trusted machine with OpenSSL 3):

1. Generate the key pair, keep the private key OFFLINE and backed up (not the licence signing key, a separate one):
   ```
   openssl genpkey -algorithm ed25519 -out update_signing.pem
   openssl pkey -in update_signing.pem -pubout -outform DER | tail -c 32 | openssl base64 -A
   ```
   The second command prints the public key (base64 of 32 raw bytes).
2. GitHub, repository Settings, Secrets and variables, Actions: new repository secret `UPDATE_SIGNING_KEY` with the full text of
   `update_signing.pem` (including the BEGIN/END lines). Without this secret the workflows skip signing.
3. Put the printed public key into `UPDATE_PUBKEY` in `desktop/src/updater.rs`, bump the version and release.
   Tills that run an older build (no key yet) keep accepting unsigned updates, so this release itself is installed as before; from
   then on every update must carry a valid signature, otherwise it is refused.
4. Sign manually if ever needed: `scripts/sign_update.sh BariBiz.exe X.Y.Z update_signing.pem` writes `BariBiz.exe.sha256`
   and `BariBiz.exe.sig`. The signed text is `<sha256 hex lowercase>:<version without v>`; the signature is base64 of the raw 64 bytes.
5. Server hosted updates: put the content of `BariBiz.exe.sig` into `latest.json` as `signature`.

Order matters: publish the first signed release only after the key is in the secret, and do not lose the private key (an unsigned
or differently signed build can no longer update tills that carry the public key; recovery would be a manual re-install).
Windows Authenticode (a purchased code-signing certificate) is a separate, later step.
