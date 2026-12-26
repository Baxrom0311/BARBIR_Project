# V2 kafe — 3-bosqich: ofitsiant ilovasi va kafe analitikasi (2026-12-26)

## Ofitsiant ilovasi (Flutter, mavjud `mobile/` ichida "Ofitsiant rejimi")
Telefon kassaga Wi-Fi (lokal server, `desktop/src/sync/local_http/`) orqali ulanadi — mavjud juftlash/token bilan.
Faqat `CafeFeatures.waiter_app == true` va `tables == true` bo'lsa ko'rinadi (`GET /api/v1/shop/features`).

### Lokal server HTTP shartnomasi (desktop tomoni keyin yoziladi; mobil shu shartnoma bo'yicha)
Hammasi mavjud lokal auth bilan. JSON snake_case. Pul — butun so'm (i64).
- `GET /api/v1/cafe/menu` →
  `{"categories":[{"name":"Lavash","items":[{"product_id":"..","name":"Lavash katta","price":32000,"available":true,"modifier_group_ids":["g1"]}]}],
    "modifier_groups":[{"id":"g1","name":"Qo'shimcha","min_select":0,"max_select":3,"options":[{"product_id":"..","name":"Pishloq","price":3000}]}]}`
  Stop-list (`stop_list` moduli): to'xtatilgan taom / variantda `"available":false,"stop_reason":"manual"|"auto","stop_label":"TUGADI"|"xomashyo tugadi"`
  qo'shiladi (to'xtatilmagan bo'lsa bu maydonlar yo'q). Bunday taomli `POST` → `422` ("... tugadi (stop-list) ... olib tashlang").
- `GET /api/v1/cafe/tables` →
  `{"tables":[{"id":"t1","label":"5","zone":"Zal","seats":4,"open_order_id":"o1"|null,"total":96000,"opened_at":"2026-12-26T12:05:00+05:00","waiter":"Ali"}]}`
- `GET /api/v1/cafe/orders/{id}` →
  `{"id":"o1","table_id":"t1","table_label":"5","waiter":"Ali","guests":2,"note":"","opened_at":"..","total":96000,
    "lines":[{"id":"l1","product_id":"..","name":"Lavash katta","qty":2,"price":32000,"note":"piyozsiz","kitchen_sent_qty":2,"is_modifier":false}]}`
- `POST /api/v1/cafe/orders` body
  `{"client_request_id":"uuid-v7","table_id":"t1","waiter":"Ali","guests":2,"note":"",
    "lines":[{"product_id":"..","qty":1,"note":"","modifier_product_ids":["..",".."]}],"send_to_kitchen":true}`
  → stolning ochiq buyurtmasiga qo'shadi (yo'q bo'lsa ochadi); `send_to_kitchen` bo'lsa yuborilmagan qatorlar oshxona printeriga chiqadi.
  `client_request_id` bo'yicha idempotent (takror POST ikki marta qo'shmaydi). Javob: yuqoridagi order JSON + `"kitchen":"printed|failed|skipped"`.
  Xatolar: `409 table_busy_other_waiter` (ixtiyoriy), `422 {"error":"validation","message":"..."}`, `404`.
- To'lov telefonda emas — kassada ("To'lash").

### Mobil UI
Pastki navigatsiyada (faqat kafe + waiter_app) "Ofitsiant" tabi: stollar to'ri (bo'sh/band, summa, vaqt) → stol → buyurtma ekrani
(kategoriyalar + taom kartalari, modifikator bottom-sheet, izoh, savat, "Oshxonaga yuborish") → mavjud qatorlar (yuborilgan ✓ belgisi).
Ofitsiant ismi: sozlamalarda bir marta. Internet/ulanish yo'q bo'lsa — aniq xato, qayta urinish (client_request_id saqlanadi).

## Kafe analitikasi
- Desktop (Ombor → Analitika ichida kafe rejimida yangi "Kafe" tab, yangi fayllar `desktop/src/cafe/analytics.rs`,
  `desktop/ui/cafe/cafe_analytics_tab.slint`, `desktop/src/callbacks/cafe_analytics.rs`): davr (bugun / 7 kun / 30 kun),
  buyurtmalar soni, o'rtacha chek, xizmat haqi jami, Shu yerda/Olib ketish/Yetkazish ulushi, soatlar bo'yicha buyurtmalar (bar chart),
  TOP-10 taom (soni, tushum, foyda — foyda faqat Ombor rejimida), oshxona cheki xatolari soni, o'rtacha buyurtmadagi taomlar soni.
  Manba: `cafe_orders` + `sales` + `sale_items` (vozvratlar chiqarilgan).
- Backend: `GET /api/v1/cafe/stats?from=YYYY-MM-DD&to=YYYY-MM-DD` (shop auth) → shu ko'rsatkichlar JSON; mobil egasi ekranida
  (Analitika) kafe do'konlarida kartochka.
