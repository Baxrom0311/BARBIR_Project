# Kafe 4-bosqich: Oshxona ekrani (KDS) va "Buyurtmangiz tayyor" tablosi

Modullar: `kds` ("Oshxona ekrani") va `order_board` ("Buyurtma tayyor" ekrani) — `CafeFeatures` da. Ikkalasi ham faqat
`business_type` = `fastfood` / `cafe` bo'lganda ishlaydi; do'konda yoki modul o'chiq bo'lsa hech narsa yozilmaydi va
sahifalar 404. Sync payloadlari o'zgarmaydi (hammasi lokal).

## Holat modeli (`desktop/src/cafe/prep.rs`, jadval `cafe_prep_tickets`, lokal)

- Oshxonaga har bir yuborish = bitta **tayyorlash cheki** (qog'oz chek bilan bir xil qatorlar: `kitchen_qty() > 0`,
  modifikator variantlari `+ Pishloq x1` ko'rinishida, taom izohi, buyurtma izohi, `+ QO'SHIMCHA` belgisi).
  - Fast-food / to'langan buyurtma: checkout tranzaksiyasi ichida (`orders::insert_order_tx` -> `prep::on_paid_order_tx`;
    xato sotuvni hech qachon to'xtatmaydi). Tabloda ko'rinadi (`on_board = 1`).
  - Stol bosqichi (to'lanmagan, `kitchen::send_open_order_round`): bosqich "yuborildi" deb yozilgandan keyin.
    Raqami yo'q (`STOL 5`), tabloda ko'rinmaydi. To'langanda shu stol cheklari to'langan buyurtmaga bog'lanadi.
  - Oshxona printeri yo'q, lekin `kds` yoqilgan: stol bosqichi faqat ekranga ketadi (`RoundResult::ToScreen`), qog'oz yo'q.
    Printer sozlangan bo'lsa — qog'oz avvalgidek hal qiladi (chiqmasa ekranga ham yozilmaydi, qayta yuboriladi).
- Chek holati: `cooking` -> `ready` ("Tayyor") -> `served` ("Berildi"); `ready` -> `cooking` ("Qaytarish").
  Chek yo'q = `new`. Buyurtma holati = cheklar yig'indisi: biror `cooking` -> tayyorlanmoqda, aks holda biror `ready` ->
  tayyor, aks holda berildi.
- Kassa: "Bugungi buyurtmalar" da "TAYYORLASH" ustuni — "Tayyor" / "Berildi" (planshetsiz ham ishlaydi).

## Sahifalar (`desktop/src/sync/local_http/cafe_screens.rs`)

Kassaning Wi-Fi serveri (port 8080), telefon tokeni ishlatilmaydi. Har ekranning o'z kaliti URL da (`?k=`, sozlamalar
`cafe_kds_key`, `cafe_board_key`, 20 hex belgi, faqat lokal). Tablo kaliti faqat o'qiydi, KDS kaliti yozadi.
Noto'g'ri kalit = 403 va IP ning muvaffaqiyatsiz urinishi (telefon API bilan bir limit). Avval modul tekshiriladi (404).

| So'rov | Javob |
|---|---|
| `GET /cafe/kds?k=` | oshxona sahifasi (HTML, ES5, tashqi fayl yo'q) |
| `GET /cafe/kds/data?k=` | `{"tickets":[{id,order_no,heading,order_type,type_label,table,extra,note,age_sec,lines:[{i,name,qty,note,modifier,struck}]}],"ready":[{id,heading,age_sec}]}` |
| `POST /cafe/kds/strike?k=&t=&i=` | qatorni chizish / qaytarish -> `{"ok":bool}` |
| `POST /cafe/kds/ready?k=&t=` | cooking -> ready |
| `POST /cafe/kds/undo?k=&t=` | ready -> cooking |
| `POST /cafe/kds/served?k=&t=` | shu buyurtmaning tayyor cheklari -> served |
| `GET /cafe/board?k=` | tablo sahifasi (HTML) |
| `GET /cafe/board/data?k=` | `{"store":"..","cooking":[12,14],"ready":[11]}` |

- Sahifalar har 2 soniyada so'raydi. Yosh (`age_sec`) kassa soatidan hisoblanadi; 10 daqiqadan sariq, 20 dan qizil.
- KDS: 12 soatdan eski cheklar ko'rinmaydi; "Tayyor" qatori 30 daqiqa turadi (Berildi / Qaytarish).
- Tablo: bugungi raqamli buyurtmalar; tayyor raqam 5 daqiqa yoki "Berildi" gacha turadi. Yangi tayyor raqamda qisqa
  ovoz (WebAudio; brauzer talabi bilan ekranga bir marta bosilgandan keyin) va 15 soniya miltillash.
- Tablo uchun "Buyurtma raqami" moduli ham yoqilgan bo'lishi kerak (aks holda mijoz chekida raqam yo'q).

## Sozlash

Ombor > Sozlamalar > Kassa va printer > Biznes turi: "Oshxona ekrani" / "Buyurtma tayyor ekrani" ni yoqib SAQLASH.
O'ng ustunda "EKRAN MANZILLARI": `http://<kassa-ip>:8080/cafe/kds` + `?k=...` (va `/cafe/board`). Planshet /
televizor brauzerida shu manzil ochiladi (bir Wi-Fi). "Yangi kalit" — eski manzillar ishlamay qoladi.
