# V2: Kafe / Fast-food rejimi — dizayn va modul shartnomasi (2026-12-26)

## Maqsad
Bitta dastur, biznes turi sozlamada tanlanadi: **Do'kon** (hozirgi, o'zgarmaydi), **Fast-food**, **Kafe**.
Egasi birinchi sozlashda (va keyin Sozlamalarda) qaysi modullardan foydalanishini o'zi yoqadi/o'chiradi.
Hamma modullar kodda bor, mijoz faqat keraklisini yoqadi.

1-bosqich (shu branch): **fast-food** — menyu tugmalari (rasmsiz plitkalar), buyurtma raqami, "Shu yerda / Olib ketish",
taomga izoh ("piyozsiz"), **oshxona printeri** (oshpazlar tomonida alohida printer, narxsiz oshxona cheki),
qoldiqsiz sotiladigan taomlar, xizmat haqi % (ixtiyoriy).
2-bosqich (keyin): modifikatorlar, stollar/zal, ofitsiant telefoni, texnik karta (retsept bo'yicha xomashyo ayirish), bir nechta oshxona stansiyasi.

## Izolyatsiya qoidalari (MUHIM)
- `main` da boshqa ish (audit tuzatishlari) ketyapti. Kafe kodi **yangi fayllarda**: `desktop/src/cafe/`, `desktop/ui/cafe/`,
  `backend/internal/cafe/` (yoki `db/cafe.go`), `backend/internal/db/migrations/018_cafe.sql`.
- Mavjud fayllarga faqat kichik ilgak (hook) qatorlari qo'shiladi va ular **`business_type == "shop"` (standart) bo'lsa hech narsani o'zgartirmaydi**.
  Do'kon mijozlarining xatti-harakati, sync payloadi (ortiqcha maydon yo'q — `skip_serializing_if`) bir bayt ham o'zgarmasligi kerak.
- Lokal build/test yo'q (egasining Mac'i qotadi). Kod ko'z bilan tekshiriladi, CI (`ci.yml`, `exe.yml`) kompilyatsiya qiladi. Go uchun bitta `go build ./... && go vet ./...` mumkin.
- Runtime yo'llarda `.unwrap()`/`.expect()` yo'q. Printer yo'q bo'lsa — sotuv baribir o'tadi, faqat ogohlantirish.
- UI matni o'zbek (lotin), 1024x768, tugmalar ≥ 48px.

## Ma'lumot modeli (desktop SQLite)
Migratsiya `desktop/src/cafe/schema.rs` dagi `pub fn migrate(conn: &rusqlite::Connection) -> rusqlite::Result<()>` ichida, idempotent
(`CREATE TABLE IF NOT EXISTS`, ustun borligini `pragma_table_info` bilan tekshirib `ALTER`). `db/mod.rs` migratsiya oxirida bitta qator bilan chaqiriladi.

```sql
-- taom qoldiqsiz sotiladimi (1 = oddiy tovar, qoldiq tekshiriladi va ayiriladi; 0 = taom, qoldiq tekshirilmaydi/ayirilmaydi)
ALTER TABLE products ADD COLUMN track_stock INTEGER NOT NULL DEFAULT 1;

CREATE TABLE IF NOT EXISTS cafe_menu_items (      -- menyu plitkasi (mahsulotlar jadvaliga tegmaslik uchun alohida)
  product_id TEXT PRIMARY KEY REFERENCES products(id),
  sort_order INTEGER NOT NULL DEFAULT 0,
  tile_color TEXT NOT NULL DEFAULT '',            -- '' = kategoriya rangi
  is_visible INTEGER NOT NULL DEFAULT 1,
  send_to_kitchen INTEGER NOT NULL DEFAULT 1      -- ichimlik (kola) oshxonaga chiqmasin: 0
);

CREATE TABLE IF NOT EXISTS cafe_orders (
  id TEXT PRIMARY KEY,                            -- UUID v7
  sale_id TEXT NOT NULL UNIQUE REFERENCES sales(id),
  order_no INTEGER NOT NULL,                      -- kunlik raqam, har kuni 1 dan
  order_day TEXT NOT NULL,                        -- 'YYYY-MM-DD' (lokal vaqt)
  order_type TEXT NOT NULL DEFAULT 'dine_in',     -- dine_in | takeaway | delivery
  table_label TEXT NOT NULL DEFAULT '',           -- 2-bosqich
  note TEXT NOT NULL DEFAULT '',
  service_charge_uzs INTEGER NOT NULL DEFAULT 0,
  kitchen_status TEXT NOT NULL DEFAULT 'pending', -- pending | printed | failed | skipped
  kitchen_printed_at TEXT,
  created_at TEXT NOT NULL,
  UNIQUE(order_day, order_no)
);

CREATE TABLE IF NOT EXISTS cafe_order_lines (     -- oshxona cheki uchun (izohlar bilan)
  id TEXT PRIMARY KEY,
  order_id TEXT NOT NULL REFERENCES cafe_orders(id),
  product_id TEXT NOT NULL,
  name TEXT NOT NULL,
  qty INTEGER NOT NULL,
  note TEXT NOT NULL DEFAULT '',
  to_kitchen INTEGER NOT NULL DEFAULT 1
);
```

## Sozlamalar (settings jadvali, kalit `cafe_features`, JSON)
`desktop/src/cafe/features.rs`:
```rust
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CafeFeatures {
    pub business_type: String,        // "shop" (standart) | "fastfood" | "cafe"
    pub menu_grid: bool,              // Kassada menyu plitkalari
    pub order_numbers: bool,          // Kunlik buyurtma raqami (chekda katta)
    pub order_types: bool,            // Shu yerda / Olib ketish tanlovi
    pub delivery: bool,               // + Yetkazib berish
    pub item_notes: bool,             // Taomga izoh
    pub kitchen_printer: bool,        // Oshxona printeri
    pub kitchen_printer_name: String, // Windows printer nomi ('' = o'chiq)
    pub kitchen_copies: u32,          // 1..3
    pub service_charge_pct: u32,      // 0..30, 0 = o'chiq
    pub service_charge_dine_in_only: bool,
    pub sell_without_stock: bool,     // track_stock=0 taomlarni qoldiqsiz sotish
    // 2-bosqich (hozir UI'da "Tez kunda" deb o'chiq ko'rsatiladi):
    pub modifiers: bool,
    pub tables: bool,
    pub waiter_app: bool,
    pub recipes: bool,
}
impl Default -> business_type "shop", hamma bool false, kitchen_copies 1.
impl CafeFeatures {
    pub fn load(db: &Database) -> Self;                 // buzuq JSON -> Default (POS hech qachon to'xtamaydi)
    pub fn save(&self, db: &Database) -> Result<(), String>;   // validate + set_setting + outbox `cafe_features` (ixtiyoriy)
    pub fn preset(kind: &str) -> Self;                  // "shop" | "fastfood" | "cafe" — tavsiya etilgan to'plam
    pub fn is_cafe(&self) -> bool;                      // business_type != "shop"
    pub fn version() -> u64;                            // ShopProfile kabi AtomicU64, UI yangilash uchun
}
```
Presetlar: `fastfood` = menu_grid, order_numbers, order_types, item_notes, kitchen_printer, sell_without_stock = true; service 0.
`cafe` = fastfood + service_charge_pct 10 + service_charge_dine_in_only.

## Sotuv bilan bog'lanish (bitta tranzaksiya)
`CheckoutInput` ga yangi ixtiyoriy maydon (mavjud chaqiruvlar `..` bo'lmagani uchun hamma `CheckoutInput {..}` literallariga `cafe: None` qo'shiladi):
```rust
#[serde(default, skip_serializing_if = "Option::is_none")]
pub cafe: Option<crate::cafe::CafeOrderMeta>,
```
```rust
// desktop/src/cafe/orders.rs
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CafeOrderMeta {
    pub order_type: String,              // dine_in | takeaway | delivery
    pub table_label: String,
    pub note: String,
    pub service_charge_uzs: i64,         // kassada hisoblangan, chek jami ga QO'SHILADI
    pub lines: Vec<CafeLineMeta>,        // izohlar (product_id + qty + note)
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct CafeLineMeta { pub product_id: String, pub qty: i64, pub note: String }

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CafeOrderRecord {
    pub id: String, pub sale_id: String, pub order_no: i64, pub order_day: String,
    pub order_type: String, pub table_label: String, pub note: String,
    pub service_charge_uzs: i64, pub kitchen_status: String, pub created_at: String,
    pub lines: Vec<CafeOrderLine>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct CafeOrderLine { pub product_id: String, pub name: String, pub qty: i64, pub note: String, pub to_kitchen: bool }

/// complete_sale tranzaksiyasi ICHIDA chaqiriladi (sales qatori yozilgandan keyin, outbox'dan oldin).
pub fn insert_order_tx(tx: &rusqlite::Transaction, sale_id: &str, meta: &CafeOrderMeta, now: &str) -> rusqlite::Result<CafeOrderRecord>;
/// Kunlik keyingi raqam: SELECT COALESCE(MAX(order_no),0)+1 FROM cafe_orders WHERE order_day=?
impl Database {
    pub fn cafe_order_by_sale(&self, sale_id: &str) -> DbResult<Option<CafeOrderRecord>>;
    pub fn cafe_orders_today(&self, limit: i64) -> DbResult<Vec<CafeOrderRecord>>;
    pub fn cafe_set_kitchen_status(&self, order_id: &str, status: &str) -> DbResult<()>;
    pub fn cafe_menu(&self) -> DbResult<Vec<CafeMenuTile>>;   // faol mahsulotlar + cafe_menu_items, kategoriya bo'yicha
    pub fn cafe_menu_upsert(&self, item: &CafeMenuItemInput) -> DbResult<()>;
    pub fn set_track_stock(&self, product_id: &str, track: bool) -> DbResult<()>;
}
pub struct CafeMenuTile { pub product_id: String, pub name: String, pub category: String, pub sale_price: i64,
    pub tile_color: String, pub sort_order: i64, pub send_to_kitchen: bool, pub track_stock: bool, pub stock_qty: i64 }
```
`SaleRecord` ga `#[serde(default, skip_serializing_if = "Option::is_none")] pub cafe: Option<CafeOrderRecord>` — sale outbox payloadi
faqat kafe sotuvida `cafe` obyektini oladi; do'kon payloadi o'zgarmaydi.

Ilgaklar `checkout.rs` da:
1. Qoldiq tekshiruvi va `UPDATE products SET stock_qty = stock_qty - ?` faqat `track_stock = 1` bo'lsa (taomlar uchun o'tkazib yuboriladi).
   (`track_stock` ustuni standart 1, shuning uchun do'konda hech narsa o'zgarmaydi.)
2. Jami: `total = items - discount + cafe.service_charge_uzs` (service charge manfiy emas, ≤ 30% subtotal — validatsiya).
3. `if let Some(meta) = &input.cafe { record.cafe = Some(crate::cafe::insert_order_tx(&tx, &sale_id, meta, &now)?) }` — outbox'dan oldin.

## Oshxona cheki (`desktop/src/cafe/kitchen.rs`)
```rust
pub fn build_kitchen_ticket_escpos(store_name: &str, order: &CafeOrderRecord, cashier: &str, cfg: &ReceiptConfig) -> Vec<u8>;
pub fn build_kitchen_ticket_tspl(...)  -> Vec<u8>;     // printer_language=tspl bo'lgan do'konlar uchun
/// Fon oqimida chop etadi, natijani cafe_orders.kitchen_status ga yozadi. Printer nomi bo'sh -> 'skipped'.
pub fn print_kitchen_ticket(db: &Database, features: &CafeFeatures, order: &CafeOrderRecord, cashier: &str) -> PrintOutcome;
```
Ko'rinishi (narxsiz, katta shrift):
```
        OSHXONA
     BUYURTMA  #27          <- ikki barobar baland/keng
     OLIB KETISH            <- teskari (oq-qora) blok
 26.12.2026 14:05   Kassir: Ali
--------------------------------
 2 x  Lavash katta
      ! piyozsiz
 1 x  Hot-dog
--------------------------------
 Izoh: tezroq
```
`to_kitchen=false` qatorlar (ichimliklar) chiqmaydi; hammasi ichimlik bo'lsa chek chiqmaydi (`skipped`).
Mijoz chekida (mavjud `build_receipt_escpos`) kafe sotuvida yuqorida katta `BUYURTMA #27` va tur, pastda `Xizmat haqi 10%` qatori — ilgak orqali,
`sale.cafe.is_none()` bo'lsa chek baytma-bayt o'zgarmaydi.

### Oshxona bo'limlari (modul `kitchen_stations`, `desktop/src/cafe/stations.rs`)
- Sozlash: Biznes turi va modullar > "Oshxona bo'limlari" modulini yoqib SAQLASH, keyin "Oshxona bo'limlari (gril, bar...)"
  tugmasi. Ko'pi bilan 4 bo'lim: nom, Windows printeri (mavjud printerlar ro'yxatidan), til (ESC/POS / TSPL), nusxa (1..3),
  "Test" tugmasi; o'ngda kategoriyalar (`products.category`) — bosilgan kategoriya tanlangan bo'limga o'tadi, yana bosilsa
  asosiy oshxona printeriga (`kitchen_printer_name`) qaytadi. Belgilanmagan kategoriyalar asosiy oshxona printeriga.
- Saqlash: LOKAL sozlama `cafe_kitchen_stations` (JSON), sinxron qilinmaydi — printer nomlari shu kompyuterniki, ularsiz
  kategoriya bog'lanishi boshqa kassada ma'nosiz. Sinxron `cafe_features` da faqat yoqish/o'chirish bayrog'i.
- Chop: chek qatorlari bo'limlarga bo'linadi; har bo'lim bir xil sarlavha (raqam/stol, tur, vaqt, izoh) va faqat o'z taomlari,
  `OSHXONA` o'rnida bo'lim nomi (`GRIL`). Modifikator qatori ("+ Pishloq") va taom izohi tepadagi taom bilan qoladi.
  Taomi yo'q bo'lim chek olmaydi. `to_kitchen=false` (ichimlik) baribir chiqmaydi: bar cheki uchun ichimlikda "Oshxonaga" yoqiq bo'lsin.
- Holat: `kitchen_status` = `printed` faqat HAMMA bo'lim chiqqanda, aks holda `failed` (xabarda chiqmagan bo'limlar).
  "Qayta chop" hamma bo'limlarni qayta chiqaradi. Stol bosqichi: har bo'limga faqat yangi taomlari; bir bo'lim chiqmasa,
  chiqqan bo'limlar (va ichimliklar) yuborilgan deb yoziladi, natija `Failed` — qayta yuborishda faqat chiqmagani chiqadi.
  KITCHEN_LOCK / in-flight himoyasi o'zgarmagan (bo'limlar lock ichida chop etiladi).
- Modul o'chiq: hamma narsa avvalgidek (bitta oshxona cheki, baytma-bayt bir xil).

## UI (Slint)
- `desktop/ui/cafe/cafe_menu_screen.slint` — Kassa `kassa-tab == 0` va `cafe-menu-grid` true bo'lsa KassaScreen o'rniga.
  Chapda kategoriya tugmalari (vertikal), o'rtada plitkalar to'ri (nom + narx, 4 ustun, ≥ 96px), o'ngda mavjud savat/to'lov dock'i qayta ishlatiladi
  (mavjud savat → mavjud to'lov oqimi; plitka bosish = mavjud "savatga qo'shish" callback'i). Yuqorida "Shu yerda | Olib ketish" segmenti,
  savat qatorida izoh tugmasi. Shtrix-kod skaneri kafe rejimida ham ishlaydi (kola, suv).
- `desktop/ui/cafe/cafe_setup.slint` — "Biznes turi va modullar": 3 katta karta (Do'kon / Fast-food / Kafe) + modullar ro'yxati (switch),
  oshxona printeri tanlash + "Test chek", xizmat haqi %. 2-bosqich modullari "Tez kunda" (o'chiq). Ombor (PIN) rejimidagi sozlamalardan ochiladi.
  Birinchi ishga tushishda (sozlama yo'q) bir marta taklif qilinadi; "Keyinroq" = do'kon.
- `desktop/ui/cafe/cafe_orders_view.slint` — bugungi buyurtmalar ro'yxati, oshxona holati, "Oshxonaga qayta chop etish".
- Menyu boshqaruvi: Ombor mahsulot formasida (kafe rejimida) "Menyuda ko'rsatish", "Oshxonaga yuborish", "Qoldiqsiz (taom)" switchlari.
- Callbacklar: `desktop/src/callbacks/cafe.rs` (`register(ui, state)`), `callbacks/mod.rs` da bitta qator.

## Backend (Go)
- `018_cafe.sql`: `products.track_stock BOOLEAN NOT NULL DEFAULT true`; `cafe_orders` (shop_id, id, sale_id UNIQUE, order_no, order_day,
  order_type, table_label, note, service_charge_uzs, created_at); `cafe_order_lines`; `shop_features` (shop_id PK, features JSONB, updated_at).
- Sync: `sale` hodisasi ixtiyoriy `cafe` obyekti bilan — sotuv bilan bir tranzaksiyada `ON CONFLICT DO NOTHING`. `cafe` yo'q bo'lsa eski yo'l.
- `track_stock=false` mahsulotga sotuv serverda ham qoldiq ayirmaydi — faqat do'kon profili `business_type` fastfood|cafe va `sell_without_stock = true` bo'lsa (desktop `cafe_stockless_enabled` bilan bir xil qoida). Do'kon (`shop`) rejimida `track_stock` e'tiborga olinmaydi: hamma mahsulot qoldiqdan ayiriladi va `/kam`da chiqadi.
- `product_upsert` payloadida ixtiyoriy `track_stock` (yo'q = true).
- Telegram: kafe do'konlarida `/bugun` va Z-hisobotda "Buyurtmalar: 84 ta, o'rtacha chek: 48 500, Shu yerda/Olib ketish" qatori; xizmat haqi jami.
- `docs/SYNC_PROTOCOL.md` ga `cafe` maydoni.

## Ishni bo'lish (parallel)
| Agent | Branch | Fayllar |
|---|---|---|
| A — desktop yadro (Rust, UI'siz) | `cafe-core` | `desktop/src/cafe/*`, `db/mod.rs` (1 qator), `db/sales/mod.rs` + `checkout.rs` ilgaklari, `printer.rs` mijoz cheki ilgagi, testlar |
| B — desktop UI | `cafe-ui` | `desktop/ui/cafe/*`, `main.slint` (minimal), `callbacks/cafe.rs`, `callbacks/mod.rs` (1 qator), `callbacks/checkout.rs` (cafe meta uzatish + oshxona cheki) |
| C — backend | `cafe-backend` | `018_cafe.sql`, models, sync handler, telegram, docs |
B agent A ning API'sini shu hujjatdagi imzolar bo'yicha ishlatadi (A hali tugatmagan bo'lishi mumkin) — imzolarni o'zgartirmang.
