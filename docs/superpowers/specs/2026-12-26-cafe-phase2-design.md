# V2 kafe — 2-bosqich: modifikatorlar, stollar (ochiq buyurtmalar), texnik karta (2026-12-26)

1-bosqich shartnomasi: `2026-12-26-cafe-fastfood-v2-design.md`. Qoidalar o'sha: hammasi `CafeFeatures` modul switchlari orqali
yoqiladi (`modifiers`, `tables`, `recipes` — hozir UI'da "Tez kunda"; har bir agent o'z switchini faollashtiradi), do'kon uchun inert,
lokal build yo'q, `.unwrap()` yo'q, Uzbek UI, yangi kod yangi fayllarda, mavjud fayllarga kichik ilgaklar.

## Fayl egaligi (konflikt bo'lmasligi uchun)
| Agent | Yangi fayllar | Ilgak qo'yishi mumkin bo'lgan mavjud fayllar |
|---|---|---|
| M — modifikatorlar | `desktop/src/cafe/modifiers.rs`, `desktop/ui/cafe/cafe_modifiers.slint`, `desktop/src/callbacks/cafe_modifiers.rs` | `cafe/schema.rs` (o'z jadvallari, alohida `migrate_modifiers` fn), `cafe/kitchen.rs` (faqat qator formatlash), `ui/cafe/cafe_menu_screen.slint` (plitka bosilganda popup), `callbacks/cafe.rs` (plitka bosish yo'lida 1 ta ilgak), `ui/cafe/cafe_menu_admin.slint` + `callbacks/cafe_menu_admin.rs` (guruh biriktirish) |
| T — stollar | `desktop/src/cafe/open_orders.rs`, `desktop/ui/cafe/cafe_tables.slint`, `desktop/src/callbacks/cafe_tables.rs` | `cafe/schema.rs` (alohida `migrate_open_orders` fn), `cafe/orders.rs` (`CafeLineMeta.kitchen_sent_qty`), `cafe/kitchen.rs` (faqat yuborilmagan qoldiqni chop etish), `ui/cafe/cafe_menu_screen.slint` (sarlavhadagi "Stol" tugmasi + qayta chop tugmasi), `callbacks/cafe.rs` (checkout_meta'da sent qty), `main.slint` (import/export) |
| R — texnik karta | `desktop/src/cafe/recipes.rs`, `desktop/ui/cafe/cafe_recipe_editor.slint`, `desktop/src/callbacks/cafe_recipes.rs` | `cafe/schema.rs` (alohida `migrate_recipes` fn), `db/sales/checkout.rs` (1 ilgak), `db/sales/refund.rs` (ingredient qaytarish + xizmat haqi qaytarish), `callbacks/cafe_menu_admin.rs`/`ui/cafe/cafe_menu_admin.slint` faqat "Texnik karta" tugmasi qatori, `main.slint` (import/export) |
`schema.rs::migrate` oxiriga har agent faqat o'z fn chaqiruvini qo'shadi (bitta qator). `cafe/mod.rs` ga `pub mod <fayl>;` qatori.

## M — Modifikatorlar
Modifikator = oddiy mahsulot (narx, qoldiq/ingredient, fiskal, foyda — hammasi mavjud yo'l bilan ishlaydi), menyuda ko'rinmaydi.
```sql
CREATE TABLE IF NOT EXISTS cafe_modifier_groups (id TEXT PRIMARY KEY, name TEXT NOT NULL, min_select INTEGER NOT NULL DEFAULT 0,
  max_select INTEGER NOT NULL DEFAULT 1, sort_order INTEGER NOT NULL DEFAULT 0, is_active INTEGER NOT NULL DEFAULT 1);
CREATE TABLE IF NOT EXISTS cafe_modifier_options (group_id TEXT NOT NULL REFERENCES cafe_modifier_groups(id),
  product_id TEXT NOT NULL REFERENCES products(id), sort_order INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (group_id, product_id));
CREATE TABLE IF NOT EXISTS cafe_product_modifier_groups (product_id TEXT NOT NULL REFERENCES products(id),
  group_id TEXT NOT NULL REFERENCES cafe_modifier_groups(id), sort_order INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (product_id, group_id));
```
- Modifikator mahsulotlari `cafe_menu_items.is_visible = 0` bilan saqlanadi (menyuda chiqmaydi).
- Kassada: guruhi bor taom plitkasi bosilsa popup (guruhlar, min/max, narx `+3 000`), "Qo'shish" → asosiy taom + tanlangan modifikator
  mahsulotlari oddiy savat qatorlari bo'lib qo'shiladi (mavjud `add_matched_product_to_cart` yo'li). Savatda modifikator qatori `+ Pishloq` ko'rinishida.
- Oshxona chekida `to_kitchen` modifikator qatorlari `  + Pishloq x1` ko'rinishida (alohida qator, ota taomga bog'lash 3-bosqichda).
- Admin: guruh yaratish/tahrirlash (nom, min/max, variantlar = mahsulotlar), taomga guruh biriktirish.

## T — Stollar va ochiq buyurtmalar
```sql
CREATE TABLE IF NOT EXISTS cafe_tables (id TEXT PRIMARY KEY, label TEXT NOT NULL, zone TEXT NOT NULL DEFAULT '',
  seats INTEGER NOT NULL DEFAULT 4, sort_order INTEGER NOT NULL DEFAULT 0, is_active INTEGER NOT NULL DEFAULT 1);
CREATE TABLE IF NOT EXISTS cafe_open_orders (id TEXT PRIMARY KEY, table_id TEXT REFERENCES cafe_tables(id),
  table_label TEXT NOT NULL DEFAULT '', order_type TEXT NOT NULL DEFAULT 'dine_in', waiter TEXT NOT NULL DEFAULT '',
  guests INTEGER NOT NULL DEFAULT 0, note TEXT NOT NULL DEFAULT '', opened_at TEXT NOT NULL, updated_at TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'open');            -- open | paid | cancelled
CREATE TABLE IF NOT EXISTS cafe_open_order_lines (id TEXT PRIMARY KEY, order_id TEXT NOT NULL REFERENCES cafe_open_orders(id),
  product_id TEXT NOT NULL, sold_as_pack INTEGER NOT NULL DEFAULT 0, qty INTEGER NOT NULL, note TEXT NOT NULL DEFAULT '',
  kitchen_sent_qty INTEGER NOT NULL DEFAULT 0, added_at TEXT NOT NULL);
-- keyin qo'shilgan (ALTER, nullable): marking_code TEXT — stolga skanerlangan markirovkali shishaning DataMatrix kodi
```
- Izohlar va DataMatrix kodlari savat QATORIDA (`CartLine.note` / `marking_code`): har qator o'z izohi va kodi bilan
  ochiq buyurtmaga yoziladi va stol savati qayta qurilganda qatorga qaytadi. Kafe rejimida skaner / oddiy plitka faqat
  oddiy qatorga (izohsiz, kodsiz, ostida variantlari yo'q) qo'shiladi; do'kon rejimi o'zgarmagan.
- Oqim: stol tanlash → menyu (savat shu stolga bog'liq) → "Oshxonaga yuborish" (to'lovsiz; faqat `qty - kitchen_sent_qty` qoldig'ini
  oshxona chekiga chiqaradi, so'ng `kitchen_sent_qty = qty`) → keyin qo'shimcha taomlar → yana yuborish → "To'lash" (ochiq buyurtma
  savatga yuklanadi, mavjud checkout; `CafeOrderMeta.table_label` to'ldiriladi; `status = 'paid'`).
- `CafeLineMeta` ga `#[serde(default)] pub kitchen_sent_qty: i64` — checkout'dan keyingi oshxona chekida faqat yuborilmagan qoldiq chiqadi
  (fast-food'da 0, ya'ni hammasi chiqadi — 1-bosqich xatti-harakati o'zgarmaydi).
- Stollar xaritasi: plitkalar (bo'sh — kulrang, band — yashil + summa + ochilgan vaqt), zona filtri; stollarni sozlash (qo'shish/nom/o'chirish).
- Ochiq buyurtmalar dastur qayta ishga tushganda saqlanib qoladi (SQLite). Sinxronizatsiya hozircha yo'q (lokal).
- Ochiq buyurtmani boshqa stolga ko'chirish, bekor qilish (sabab bilan, Ombor PIN).
- Phase-1 qoldiq: kafe menyu ekraniga "qaytim kartasida qayta chop etish" tugmasi (KassaScreen'dagi kabi, mavjud callback).

## R — Texnik karta (retsept)
```sql
CREATE TABLE IF NOT EXISTS cafe_recipes (product_id TEXT NOT NULL REFERENCES products(id),   -- taom
  ingredient_id TEXT NOT NULL REFERENCES products(id),                                       -- xomashyo (kg/litr/dona)
  qty_base INTEGER NOT NULL,                       -- 1 porsiyaga, ingredientning base birligida (gramm / ml / dona)
  PRIMARY KEY (product_id, ingredient_id));
```
- `checkout.rs` ilgagi (tranzaksiya ichida): retsepti bor taom sotilganda har ingredient uchun `qty_base * sotilgan_porsiya` ayiriladi.
  Sotuvni HECH QACHON bloklamaydi (oshxona haqiqati); yetmasa 0 gacha tushadi va yetishmovchilik log/ogohlantirish. Har ingredient ayirmasi
  uchun mavjud `stock_adjust` outbox hodisasi (sabab "retsept") — server qoldig'i ham to'g'ri bo'ladi (backend o'zgarishi kerak emas;
  `stock_adjust` payload formatini `db/` dagi mavjud enqueue'dan oling).
- Foyda aniqligi: retseptli taomning `unit_cost` = Σ(ingredient tannarxi × miqdor) sotuv vaqtidagi narxlarda (kg/litr narxi gramm/ml ga to'g'ri
  bo'linadi — `crate::weight` qoidalari).
- Vozvrat: ingredientlar qaytariladi (teskari `stock_adjust`). Phase-1 qoldiq: kafe sotuvi vozvratida xizmat haqi proporsional qaytariladi.
- UI: Ombor mahsulot formasidagi "Kafe menyusi" bo'limida "Texnik karta" tugmasi → muharrir (ingredient qidirish, miqdor g/ml/dona,
  porsiya tannarxi va marja jonli ko'rinadi).
