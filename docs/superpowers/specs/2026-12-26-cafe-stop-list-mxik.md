# V2 kafe — Stop-list va umumiy ovqatlanish MXIK (2026-12-26)

## Stop-list (modul `stop_list`)
Kod: `desktop/src/cafe/stop_list.rs`, `desktop/src/callbacks/cafe_stop.rs`, kassa menyusi `ui/cafe/cafe_menu_screen.slint`.
- **Qo'lda:** kassa menyusida "Stop-list" tugmasi -> rejim (qizil "Tayyor"). Rejimda plitkaga bosish taomni "TUGADI" qiladi,
  yana bosish qaytaradi. PIN shart emas (kassir ham, egasi ham). Jadval `cafe_stop_list(product_id PK, stop_day, stopped_at,
  stopped_by)` (cafe schema, idempotent).
- **Avto ("xomashyo tugadi"):** `recipes` + "Qoldiqsiz taomlar" yoqilgan bo'lsa, texnik kartali qoldiqsiz taomning biror
  xomashyosi BITTA porsiyaga yetmasa (`stock_qty < qty_base`) taom o'zi to'xtatilgan ko'rinadi. Saqlanmaydi, sinxronlanmaydi,
  har o'qishda hisoblanadi. Qo'lda stop avtodan ustun. Egasi o'chira oladi: Biznes turi > "Stop-list: avto stop"
  (`CafeFeatures.stop_auto_off`, standart false = yoqiq).
- **Kunlik tozalash:** qo'lda stop "bugun uchun" (Toshkent kuni `stop_day`). Ertasi kuni hisobga olinmaydi va keyingi o'qishda
  lokal o'chiriladi. Egasi saqlab qolishi mumkin: "Stop-list: har kuni tozalash" o'chiq (`CafeFeatures.stop_keep_overnight`).
  Smena yopilishida emas, kun almashganda (bir kunda bir nechta kassir smenasi bo'lishi mumkin).
- Yangi `CafeFeatures` maydonlari false bo'lsa JSON'ga yozilmaydi (eski payload bayt-bayt bir xil).
- **Bloklash:** to'xtatilgan taom plitkada xira, narx o'rnida "TUGADI" / "xomashyo tugadi"; plitka, skaner va katalog orqali
  qo'shib bo'lmaydi (toast). Allaqachon savatda / stolda turgan taom o'zgarmaydi.
- **Ofitsiant telefoni:** menyuda `available:false` + `stop_reason` / `stop_label` (variantlar uchun ham); `POST` 422 bilan rad.
- **Sinxron:** `cafe_config` turi `stop`, key = product id, data `{product_id, stop_day, stopped_at, stopped_by}` | null
  (= to'xtatilmagan). LWW mavjud `cafe_config_versions` qoidasi bilan. Backend turni qabul qiladi (`models.CafeConfigStop`).
  Eski kassa bu turni bilmaydi -> malformed (WARN), kursor o'tadi.
- Do'kon / modul o'chiq: hech narsa o'qilmaydi, hamma ilgak `None`.

## Umumiy ovqatlanish MXIK yordamchisi
Kod: `desktop/src/cafe/mxik.rs`, `callbacks/cafe_menu_admin.rs`, `ui/cafe/cafe_menu_admin.slint` (`CafeMxikPanel`).
- Ombor > mahsulot formasi > "4 · KAFE MENYUSI" > "MXIK yordamchi": menyu kategoriyalari, har birida taomlar soni va kodsizlari.
  Kategoriyani tanlab 17 xonali kodni kiritish -> "Kodsiz taomlarga qo'llash": kod kategoriya standarti sifatida saqlanadi
  (`settings.cafe_category_mxik`, JSON) va shu kategoriyadagi KODSIZ menyu taomlariga `product_tax.mxik` qilib yoziladi
  (kodi borlariga tegilmaydi, mavjud o'ram kodi / QQS saqlanadi). Lokal (product_tax kabi sinxronlanmaydi).
- Yo'riqnoma: faqat tasdiqlangan guruh prefikslari — 10202001 asosiy menyu taomlari, 10202002 boshqa xizmatlar,
  10202003 keytering / banket. To'liq kodni egasi tasnif.soliq.uz dan oladi. Yagona to'liq kod: kombo / fast-fud to'plam
  `10202001002000000` ("dona (to'plam)") — "tekshiring" yorlig'i bilan.
- Ogohlantirish (bloklamaydi): fiskal chek yoqilgan bo'lsa formada "Fiskal chek: N ta taomda MXIK kodi yo'q", panelda ro'yxat.
  Menyuda ko'rinmaydigan mahsulotlar (masalan modifikator variantlari) hisobga olinmaydi.
