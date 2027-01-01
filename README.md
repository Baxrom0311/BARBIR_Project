> **Arxivlangan (2027-01-01).** Kod endi BARIBIZ tashkilotining alohida private repolarida (backend, desktop, mobile, web, admin, infra). Bu repo faqat tarix uchun qoldirildi.

# Bari Biz! (BARIBR / SAVDO PRO)

Offline-first retail POS and warehouse system for beverage and grocery shops in Uzbekistan.
A Windows touchscreen till (Rust + Slint, SQLite) that sells without internet and syncs to a Go + PostgreSQL cloud server,
a Flutter phone app for the owner and the warehouse, a Telegram bot and a small web panel. UI text is Uzbek (Latin).

The engineering rules and domain rules live in [`CLAUDE.md`](./CLAUDE.md). The sync contract is in
[`docs/SYNC_PROTOCOL.md`](./docs/SYNC_PROTOCOL.md), the HTTP API in [`docs/API.md`](./docs/API.md) and
`backend/api/openapi.yaml`. Releases: [`docs/RELEASING.md`](./docs/RELEASING.md). Audit notes: `docs/audit/`.

## Repository layout

| Folder | What it is |
|---|---|
| `desktop/` | The till: one native Windows `BariBiz.exe` (Rust + Slint, SQLite WAL, no WebView). Also hosts the built-in LAN sync server (:8080) and the updater. |
| `backend/` | Cloud server (Go 1.22+, PostgreSQL, Telegram bot), `cmd/server`, `cmd/tenantrestore`. |
| `mobile/` | Flutter app (Android/iOS): stocktake, warehouse intake, owner dashboard. |
| `web/` | Vue 3 + TypeScript + Tailwind web panel and landing page. |
| `installer/` | Inno Setup script (`BariBiz.iss`) and printer drivers. |
| `design/` | UI reference screens and design system. |
| `scripts/` | Release helpers (`sign_update.sh`). |
| `docs/` | Protocol, API, release and audit documents. |
| `.github/workflows/` | CI (`ci.yml`) and the quick till build (`exe.yml`). |

## Building and testing: GitHub CI only

Do not build or test on the owner's Mac (it freezes). Push a branch and let GitHub Actions do it:

- `ci.yml` runs on every push to `main` and every pull request: Go (`gofmt`, `go vet`, `go test` with a real PostgreSQL service),
  Windows `cargo test --locked`, Flutter `analyze` and `test`, and the version check (`installer/BariBiz.iss`,
  `desktop/Cargo.toml` and `desktop/Cargo.lock` must carry the same version).
- Manual runs (Actions tab, "Run workflow"): `CI` builds the optimized `BariBiz.exe`; `EXE (fast)` builds a quicker exe for trying
  a change on the till. Both upload `BariBiz.exe`, `BariBiz.exe.sha256` and, when the signing secret exists, `BariBiz.exe.sig`.

## Deploying (no secrets in this repo)

- **Server:** build `GOOS=linux GOARCH=arm64 CGO_ENABLED=0 go build ./cmd/server` in `backend/`, back up first, keep the previous binary
  as `baribiz-server.prev`, install the new one, restart the service, check `GET /health`. Configuration is environment variables
  (a `server.env`/`/etc/baribiz.env` file on the host, never committed): `DATABASE_URL`, `SYNC_TOKEN`, `LICENSE_SIGNING_KEY`,
  `LICENSE_ADMIN_TOKEN`, `TELEGRAM_BOT_TOKEN`, `UPDATES_DIR`, ... (see `backend/internal/config/config.go`). Migrations are embedded and idempotent.
  `docker-compose.yml` is a simple single-host alternative (`POSTGRES_PASSWORD` and `SYNC_TOKEN` come from a local `.env`).
  For local development run `run-backend.bat`, which asks for `DATABASE_URL` and `SYNC_TOKEN` instead of storing them.
- **Till (monoblok):** take the CI artifact, replace `BariBiz.exe` (stop the app first, keep a copy of the old exe), start it and verify the
  SHA-256 against `BariBiz.exe.sha256`. Tills also update themselves from the server or from GitHub Releases (see `docs/RELEASING.md`).
  The data (`baribiz.db`, backups) lives in `%LOCALAPPDATA%\BariBiz` and is never touched by an update.
- **Phone:** `flutter build apk --release` in `mobile/`, then install the APK.

## Printer settings (per shop)

Two settings select how receipts reach the printer. Both are stored in the till database and are set by dropping a one-line text file
into the data folder (`%LOCALAPPDATA%\BariBiz`); the file is read at the next start and then deleted.

| File | Content | Meaning |
|---|---|---|
| `printer_transport.txt` | `spooler` (default) or `usb` | `spooler`: send through the Windows print queue. `usb`: write straight to the USB printer port, for printers such as the XP-Q371U that need direct USB. |
| `printer_language.txt` | `escpos` (default) or `tspl` | `escpos`: raw ESC/POS receipts. `tspl`: receipts are converted to TSPL for label printers that only speak TSPL. |

The setting names are `printer_transport` and `printer_language`. Use `usb` + `tspl` only for the shops that need it; the default is always
`spooler` + `escpos`. `seed_demo.flag` in the same folder loads demo data once.

## Versions

One version number for the till: `desktop/Cargo.toml` = `installer/BariBiz.iss` = `desktop/Cargo.lock`. The binary also embeds the git short sha
and build date; the app shows `v1.1.0 (abc1234)` and sends it in the `X-App-Version` header.
