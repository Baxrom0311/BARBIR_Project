# Audit 2026-12-26: yagona ustuvor ro'yxat

Oltita tahlil (kod o'qish orqali, build/test ishga tushirilmagan). To'liq hisobotlar shu papkada:
`desktop-data-sync.md`, `desktop-money-domain.md`, `desktop-ui-hardware.md`, `backend.md`, `mobile.md`, `architecture.md`.
Quyida ularning eng muhim topilmalari bosqichlarga birlashtirilgan. Har band hisobotdagi tegishli topilmaga ishora qiladi.

## 1-bosqich: ma'lumot yo'qolishi va jimgina buzilishlar (P0/P1)
1. Kassa: 429/404/409/408 va 5xx tufayli sotuvlar "failed" bo'lib jimgina yo'qolishi; bitta buzuq hodisa butun navbatni to'xtatishi (desktop-data-sync #1, #2). Ko'rinadigan "yuborilmagan hodisalar" ekrani.
2. Server: `product_upsert`da `updated_at` himoyasi yo'q; noma'lum hodisa turini rad etish; noma'lum tovarga sotuv/kirim ta'siri yo'qolishi; `handover_accept` oldin kelsa yo'qolishi (backend #5-#7, architecture #4, #5).
3. Server-kassa kelishuvi: `POST /products` payloadida `cost_price`/`is_active` yo'q, kassa tashlab yuboradi (architecture #3).
4. Server: qarz hisobi to'langan qarzni ayirmaydi (backend #1).
5. `synchronous=NORMAL` va elektr o'chishi (desktop-data-sync #3).
6. Soat anchor: masofaviy `created_at` litsenziya soatini buzishi (desktop-data-sync #4).
7. Server migratsiyalari: versiya jadvali va advisory lock (backend #9, architecture #8).

## 2-bosqich: pul va xavfsizlik
1. Vozvrat bo'linishi (nasiya/karta sotuvni naqd qaytarish) (money #1).
2. "PIN esdan chiqdi" autentifikatsiyasiz (money #2).
3. PIN qulfi hisob bo'yicha (money #4); egasi PIN xeshi sinxronlanmasin (data-sync #6, architecture #10).
4. DataMatrix kassalar orasida (money #3, data-sync #9).
5. Chegirma limiti `complete_sale` ichida; vozvratni kim tasdiqlagani; kassa chiqarish/qo'yish limiti (money #9, #10).
6. Qoldiq 0 bo'lganda egasi ruxsati bilan sotish (data-sync #7).
7. "Jami tushum" bitta formula; `expected_cash` invarianti; nasiya naqd to'lovi smenaga (money #5-#7); foyda (tannarx 0, chiqim) (money #8).
8. LAN serverda do'kon tokeni (data-sync #8, architecture #9); litsenziya reestri Postgres'ga (backend #2); juftlash tokeni (backend #3).

## 3-bosqich: kassa interfeysi va qurilmalar
1. Checkout ikki marta bosish / F12 ushlab turish; "QAYTIM BERING" holati tozalanmaydi; boshqa kassa sotuvi ochiq savatni o'zgartirishi (ui-hardware #1-#3).
2. Chop etish: har ish uchun alohida natija; USB zaxira yo'li "muvaffaqiyat" demasligi; qog'oz tugashi holati; yorliq va Z-yopish UI oqimida bloklanishi (ui-hardware #6-#8).
3. Skaner buferi 64 bayt: DataMatrix (83-130 belgi) kesiladi (ui-hardware #10).
4. Avto-qulf va smena holati; DB Mutex zaharlanishi; `main.slint` (2077 qator) bo'lish (ui-hardware #5, #9).

## 4-bosqich: telefon
1. Do'kon identifikatori token xeshi emas, server `shop_id` (mobile F1); qo'lda qoldiq tahriri `stock_adjust` yubormaydi (F2); 4 soniyalik 2000 tovar yuklash va 2000 limit (F3, F4); invantarizatsiyada eskirgan kutilgan qoldiq (F5).
2. Release imzosi (F6); navbat crash-safe (F7); chiqishda ma'lumot tozalash (F8); PIN qulfi qayta ishga tushganda tiklanmasligi (F9); barcode generatsiyasi va GS1 (F10, F11).

## 5-bosqich: platforma va jarayon
1. Yangilanishlar imzosi (ed25519) va xesh alohida kanaldan; yangilanishdan oldin DB zaxirasi; eski .exe'ni o'chirmaslik; baza ochilmasa xabar ko'rsatish (architecture #1, #2; ui-hardware #4).
2. Versiya tamg'asi (Cargo.toml, server); CI'da Postgres; shartnoma (kontrakt) testlari; hujjatlarni to'g'rilash; `run-backend.bat` paroli; zaxiralarni tashqi joyga; vaqt maydonlari va indekslar (architecture #6, #7; backend #4, #8).
