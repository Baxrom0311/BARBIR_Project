# BARIBR (SAVDO PRO) — Full-Stack Engineering Specification & Rules

You are a Principal Full-Stack Systems Engineer building **BARIBR** (SAVDO PRO), an offline-first retail POS & Warehouse Management System for an Uzbek beverage and grocery shop running on a **Windows 10 1024x768 touchscreen POSTECH monoblock**, paired with a **Go + PostgreSQL** cloud sync server and **Telegram Bot**.

UI reference designs and design system specifications are located in the [`design/`](./design/) directory (`baribr_dual_role_design_system.md` and HTML reference screens).

## 1. STRICT TECH STACK (DO NOT DEVIATE)
- **Desktop App (`desktop/`):** **Rust + Slint GUI** (100% Native Windows `.exe`, ZERO WebView/Electron/Tauri).
  - Local DB: `rusqlite` with `bundled` and `fts5` features. Must enable `PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL; PRAGMA foreign_keys = ON;` (FULL, not NORMAL: a power cut must never lose a paid sale; the real list incl. busy_timeout is in `Database::configure_connection`).
  - Async/Sync: `tokio` + `reqwest` (MUST use `rustls-tls` to avoid OpenSSL DLL issues on Windows).
  - IDs: `uuid` (`v7` + `serde`) — ALL offline records (sales, intakes, shifts, products) use UUID v7.
  - Hardware: USB Xprinter via Windows `winspool.drv` (`windows` crate: `OpenPrinterW`, `StartDocPrinterW`, `WritePrinter` sending raw ESC/POS or TSPL bytes — fallback mock logger in dev on non-Windows). Barcode/2D DataMatrix scanner via HID input & optional USB-COM (`serialport`) with GS1 `\x1d` parser.
  - **Stability Rule:** NEVER use `.unwrap()` or `.expect()` in runtime POS/printer/network paths. The POS app must NEVER crash if printer is unplugged or internet is offline.
- **Cloud Backend (`backend/`):** **Go (1.22+)** + **PostgreSQL** (`jackc/pgx/v5/pgxpool`).
  - Idempotent Sync API (`ON CONFLICT (id) DO NOTHING`) using JSON DTOs matching Rust models exactly.
  - Interactive **Telegram Bot** (`gopkg.in/telebot.v3`) sending real-time alerts (Supplier Intakes, Low Stock, Shift Z-Report with Net Profit) and handling `/bugun`, `/qoldiq <query>`, `/kam`, `/qarz`.
- **Web (`web/`):** Vue 3 + TypeScript + Tailwind CSS (shop owner web panel). `admin/` is an empty placeholder.
- **Mobile App (`mobile/`):** **Flutter (Android & iOS)** — Modular warehouse & owner companion app synced with Go Backend (`/api/v1/sync/push` & `/api/v1/products`), featuring **Ombor Inventarizatsiyasi** (camera barcode/DataMatrix stocktake with Blok + Dona math & discrepancy tracking), Warehouse Stock/Intake, and Owner Dashboard.

## 2. SINGLE `.EXE` DUAL-ROLE & UI RULES (1024x768)
- Fixed target design canvas: **1024x768** touchscreen (minimum touch target `40-48px`, tabular numerals for all UZS prices). All UI text strictly in **Uzbek (Latin)**.
- **Role 1 — KASSIR (Default Screen):**
  - Theme Accent: **Emerald Green (`#10B981`)**. Supports **Light Mode** (`#F4F6F9` canvas, `#FFFFFF` cards, `#131B26` sidebar) & **Dark Mode (Green + Black)** (`#09090B` canvas, `#121215` cards, `#000000` sidebar).
  - **Clean Barcode-First Layout (152px cutout curved active sidebar + 56px topbar + 530px live scanned receipt table + 306px checkout dock).** Do NOT render a cluttered photo catalog grid.
  - Cashier CANNOT see purchase prices (`cost_price`), suppliers, or profit.
  - Includes **X-Report** (current shift live preview + print) and **Z-Report** (shift close + cash count + Xprinter print + auto SQLite `VACUUM INTO` backup).
  - Top-right button **`📦 Ombor (PIN)`** opens PIN Modal to unlock Warehouse mode (auto-locks back to Kassir after 5 mins of inactivity or via **`🛒 Kassa`** button).
- **Role 2 — OMBORCHI / ADMIN:**
  - Theme Accent: **Vibrant Orange (`#F97316`) + White + Black** (Light: `#F8FAFC` canvas, `#FFFFFF` cards, `#111113` black sidebar; Dark: `#09090B` canvas, `#121215` cards, `#000000` sidebar).
  - **Layout:** `164px` cutout curved active sidebar (`Ombor`, `Kirim (+)`, `Analitika`, `Ta'minotchi`, `Chiqim`, `Hisobotlar`).
  - **6-column table** displaying 2-line stock & prices (`6 blok + 2 dona` / `Jami: 38 dona`).

## 3. DOMAIN RULES (BEVERAGE WAREHOUSE & PACKING MATH)
- **Smallest Unit Storage:** ALL inventory quantities (`stock_qty`) are stored in **base units (`dona`)** as integers (`i64`), NEVER floats. Every money amount (UZS) is stored as `i64` (integer tiyin/so'm).
- **Flexible Pack Sizes:** Each product has its own `pack_qty` (`6`, `12`, `20`, `24`, `1`, etc.), optional `pack_barcode`, `sale_price` (per unit), and optional `pack_sale_price`.
- **Intake (Kirim) 2-Way Calculation:** User can enter `packs` + `units` (`total = packs * pack_qty + units`) and toggle between entering **1 Blok Cost Price** (auto-divides by `pack_qty`) or **1 Dona Cost Price**.
- **Profit Accuracy:** Every `sale_item` snapshots `unit_cost` at the moment of sale so historical Net Profit remains accurate even if future purchase prices change.
- **DataMatrix (Asl Belgisi):** Marked drinks (`is_marked = true`) record `marking_code` in `sold_markings` (UNIQUE) to prevent selling the same code twice offline.

## 4. OFFLINE-FIRST SYNC PROTOCOL (OUTBOX PATTERN)
- Every local mutation (`product_upsert`, `stock_intake`, `sale`, `shift_close`) runs in a single SQLite transaction that ALSO inserts a JSON payload into `sync_outbox (status = 'pending')`.
- A Tokio background task polls `sync_outbox` every 10 seconds and `POST`s batches to Go `/api/v1/sync/push` with `X-Device-ID` and `Authorization: Bearer <token>`. On `200 OK`, marks rows `synced`.

## 5. MONOREPO STRUCTURE
```text
BARIBR POS/
├── CLAUDE.md                        # Master Engineering Specification & Rules
├── design/                          # UI HTML Reference Screens & Design System
├── desktop/                         # 1. WINDOWS 10 NATIVE .EXE (Rust + Slint + SQLite)
│   ├── Cargo.toml
│   ├── build.rs                     # slint-build compilation
│   ├── ui/                          # Slint UI files (1024x768, 0 WebView)
│   │   ├── main.slint               # Root window (1024x768, Role & Theme management)
│   │   ├── theme.slint              # Global Theme: Light/Dark + Kassa Green / Ombor Orange
│   │   ├── components/
│   │   │   ├── sidebar.slint        # Glamstitch cutout curved sidebar
│   │   │   ├── topbar.slint         # Scanner search, Statuses, Theme, Role button
│   │   │   ├── pin_modal.slint      # Omborchi PIN lock modal
│   │   │   └── status_badge.slint   # Green/Amber/Red/Blue pill components
│   │   └── screens/
│   │       ├── kassa_screen.slint   # Barcode-first table + Dona/Blok + Checkout
│   │       ├── xz_report.slint      # X-Report and Z-Report screen
│   │       ├── ombor_screen.slint   # 6-column table (6 blok + 2 dona)
│   │       ├── intake_modal.slint   # Smart Blok (6/12/20/24) + 2-way price calc
│   │       └── analytics_screen.slint # Net profit, 7-day chart, TOP-5, Dead stock
│   └── src/
│       ├── main.rs                  # App start, Slint + Tokio worker wiring
│       ├── db/
│       │   ├── mod.rs               # SQLite (WAL + FTS5 + Auto Backup)
│       │   ├── migrations.sql       # Complete database schema
│       │   ├── products.rs          # Search (FTS5), Blok/Dona, CRUD
│       │   ├── sales/               # Sales (module folder), X/Z report, DataMatrix check, Outbox
│       │   ├── intake.rs            # Supplier intake, debt, batches
│       │   └── analytics.rs         # Net profit, TOP products, Dead stock
│       ├── hardware/
│       │   ├── printer.rs           # USB Xprinter (winspool.drv RAW ESC/POS & TSPL)
│       │   └── scanner.rs           # USB-COM (serialport) + GS1 DataMatrix parser
│       └── sync/
│           └── worker.rs            # Tokio background sync -> Go Backend (UUID v7)
├── backend/                         # 2. CLOUD SERVER (Go + PostgreSQL + Telegram Bot)
│   ├── go.mod
│   ├── cmd/server/main.go
│   └── internal/
│       ├── config/
│       ├── db/
│       ├── handlers/
│       ├── telegram/
│       └── models/
├── web/                             # 3. WEB PANEL (Vue 3 + Vite + Tailwind)
└── admin/                           # (empty placeholder)
```
