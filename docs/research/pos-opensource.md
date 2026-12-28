# Ochiq kodli POS tizimlari: taqqoslash, olinadigan g'oyalar va litsenziya xavfi (2026-12-28)

Bu hujjat huquqiy maslahat emas. Litsenziya bo'yicha yakuniy qarordan oldin yurist bilan tekshiring.

Usul: GitHub API (`gh api repos/...`: litsenziya, til, yulduzlar, oxirgi push), repolarning README va LICENSE fayllari, rasmiy hujjatlar, forumlar. Sana: 2026-12-28. Yulduz va sana shu kungi holat.

Belgilar: **[T]** tasdiqlangan (repo/API yoki rasmiy sahifa o'qildi), **[Y]** ikkinchi darajali manba (forum, katalog, uchinchi tomon sahifasi), **[N]** tasdiqlanmagan yoki taxmin.

Bog'liq hujjatlar: `docs/research/pos-global.md` (Square, Loyverse va boshqa yopiq POS'lar, 15 tavsiya), `docs/research/pos-uzbekistan.md` (mahalliy bozor, fiskal). Bu hujjat ulardagi tavsiyalarni takrorlamaydi, faqat ochiq kodli loyihalardan kelgan yangi g'oyalarni beradi.

## 0. Qisqa xulosa

- Ko'rib chiqilganlarning hech biri bizning stekimizni to'liq almashtira olmasdi. Eng yaqini Odoo Community POS, lekin u brauzerda ishlaydi, yangi sessiyani internetsiz ocholmaydi va tarozi uchun IoT kerak (5-bo'lim).
- Haqiqiy local-first (server umuman shart emas) desktop POS'lar bor: uniCenta, Chromis, Floreant, FloCafe. Lekin ularda egasi uchun bulutli sinxron va mobil ilova yo'q. Bundan tashqari ular eski Java Swing UI'da yoki Electron/WebView'da (bizning qoidaga zid).
- Ko'p loyiha GPL/AGPL. Ulardan **kod ko'chirib bo'lmaydi**, faqat g'oya olish mumkin. MIT/Apache loyihalardan kod olish mumkin, lekin bizga kerakli qism deyarli yo'q.
- Yon natija (muhim, 4.3-bo'lim): bizning o'z bog'liqligimiz **Slint** royalty-free litsenziyada ishlatilyapti va u atribusiya talab qiladi. Kodda `AboutSlint` ham, saytda Slint belgisi ham topilmadi. Buni tuzatish S hajmli ish.

## 1. Loyihalar bo'yicha ma'lumot

### 1.1 Asosiy ro'yxat (so'ralgan loyihalar)

**Odoo POS (Community)**. Repo: https://github.com/odoo/odoo
- Litsenziya: LGPL-3.0. `point_of_sale/__manifest__.py` da `'license': 'LGPL-3'` yozilgan. GitHub repoga NOASSERTION ko'rsatadi, chunki LICENSE faylida LGPL va GPL matni birga turadi [T].
- Stek: Python serveri, PostgreSQL, brauzerdagi JS (OWL) POS [T].
- Faollik: 56 719 yulduz, oxirgi push 2026-12-28, `addons/point_of_sale` ga oxirgi commit 2026-12-28 [T].
- Oflayn: qisman. Sessiya onlayn ochilganda mahsulot, mijoz va narxlar brauzerga (IndexedDB) yuklanadi. Shundan keyin sotish va chek chop etish oflayn ishlaydi, buyurtmalar "sinxronlanmagan" bo'lib saqlanadi va internet qaytganda yuboriladi. **Yangi sessiyani internetsiz ochib bo'lmaydi** [Y: Odoo forum, Cybrosys javobi, v18]. Odoo'ning umumiy oflayn hujjati bu rejimni "qisqa muddatli yechim" deb ataydi, oflayn ma'lumotga 2 GB chegara qo'yilgan [T: v19/v20 umumiy hujjat, POS uchun alohida emas].
- Ko'p do'kon: bor, ma'lumot barcha do'konlar bo'yicha birlashadi [T].
- Qurilmalar: mijoz displeyi HDMI/USB-C ikkinchi ekranda, boshqa qurilmada yoki IoT orqali ishlaydi [T]. Tarozi uchun "IoT tizimi talab qilinadi" [T]. ePOS printerlar brauzerdan to'g'ridan-to'g'ri ishlaydi [T]. Forum javobiga ko'ra IoT ilovasi faqat Enterprise'da [Y]. Community uchun pullik uchinchi tomon IoT modullari bor (Viindoo, Oudu) [Y].
- Sinxron modeli: serverga markazlashgan. Oflayn buyurtmalar navbatga yoziladi va keyin yuboriladi [Y].
- E'tiborli: narx ro'yxatlari (pricelist), sodiqlik/kupon dasturlari, mijoz displeyi, elektron narx yorliqlari, to'lov terminallari (Adyen, Stripe, Worldline) [T: hujjat menyusi]. OCA hamjamiyati `OCA/pos` repoda 18.0 uchun qo'shimcha modullar chiqaradi (AGPL-3.0). Masalan: `pos_blind_session_closing` (kutilgan summani yashirib yopish), `pos_full_refund`, `pos_product_multi_barcode`, `pos_order_remove_line`, `pos_product_expiry`, `pos_user_restriction` [T].

**ERPNext / Frappe POS**. Repo: https://github.com/frappe/erpnext
- Litsenziya: GPL-3.0. Stek: Python (Frappe), MariaDB, JS. 42 559 yulduz, push 2026-12-28. POS sahifasiga oxirgi commit 2026-12-18 [T].
- Oflayn: o'rnatilgan POS'da **yo'q**. v12 gacha brauzer oflayn POS bor edi, v13 da olib tashlangan. Hozirgi model: har bir terminal alohida ERPNext nusxasi bo'lib, Event Streaming bilan sinxronlanadi [Y: discuss.frappe.io, ClefinCode]. Rasmiy POS hujjati oflayn haqida hech narsa demaydi [T].
- Ko'p do'kon: ERP darajasida bor (kompaniya/ombor) [Y].
- Qurilmalar: rasmiy hujjatda yo'q [T]. Asosan brauzer orqali chop etish [N].
- E'tiborli: to'liq buxgalteriya, sodiqlik dasturlari [T].

**POS Awesome (ERPNext uchun)**. Asl repo https://github.com/ucraft-com/POS-Awesome: GPL-3.0, Vue, 525 yulduz, oxirgi push 2024-08-12 (amalda to'xtagan) [T]. Faol fork https://github.com/defendicon/POS-Awesome-V15: GPL-3.0, TypeScript, 124 yulduz, push 2026-12-26, ERPNext v15/v16 [T].
- Oflayn: fakturalar, mijozlar va to'lovlarni oflayn yaratish mumkin. Tez sotiladigan mahsulotlar katalogi IndexedDB'da, servis-worker bor. Fon sinxroni navbatni qayta yuboradi. Oflayn fakturalar o'z so'rov identifikatorini saqlaydi, shuning uchun qayta urinishda dublikat bo'lmaydi. Kassa harakatlari client request ID bilan idempotent yuboriladi. "Oflayn sotuvda qoldiqni tekshirmaslik" sozlamasi bor, sinxronda server qayta tekshiradi. Almashtirish (exchange) faqat onlayn ishlaydi [T: README].
- Qurilmalar: QZ Tray orqali xom ESC/POS (chek), ZPL/EPL (yorliq), tortma impulsi va qog'oz kesish. Chek kengligi 42 yoki 32 belgi. Tarozi shtrix-kodi bor. Alohida mijoz displeyi bor, u oflayn "snapshot" saqlaydi [T: README].
- E'tiborli: kassir PIN almashtirish, supervayzer ruxsati, smena va kassa harakatlari, qaytarish va almashtirish, sodiqlik, kupon, sovg'a kartasi, PO, yorliq chop etish [T].

**POSNext (ERPNext uchun, yangi)**. Repo: https://github.com/BrainWise-DEV/POSNext. AGPL-3.0, Python/Vue, 180 yulduz, push 2026-12-24 [T]. Oflayn-birinchi: IndexedDB, Service Worker, Web Workers. Fakturalar mahalliy saqlanadi va keyin yuklanadi. Konflikt yechimi (ikki terminal bitta qoldiqni sotsa) tavsiflanmagan. Mijoz displeyi faqat rejada [T: README].

**Open Source Point of Sale (OSPOS)**. Repo: https://github.com/opensourcepos/opensourcepos
- Litsenziya: MIT, **lekin qo'shimcha shart bilan**: "footer signatures ... MUST BE RETAINED, MUST BE VISIBLE IN EVERY PAGE and CANNOT BE MODIFIED", ya'ni versiya va opensourcepos.org havolasi har sahifada ko'rinishi shart. Shu sabab GitHub NOASSERTION ko'rsatadi [T: LICENSE].
- Stek: PHP 8.2+, CodeIgniter 4, MySQL/MariaDB, Bootstrap 3. 4 575 yulduz, push 2026-12-27 [T].
- Oflayn: yo'q, veb-server shart [T: README'da oflayn haqida gap yo'q; arxitektura bo'yicha xulosa].
- Qurilmalar: chek chop etish va shtrix-kod yorliqlari (brauzer orqali). Tortma haqida aytilmagan [T].
- E'tiborli: sovg'a kartalari, mukofotlar, ko'p bosqichli soliq, SMS, restoran stollari, kassa yopish (cash-up), takliflar va fakturalar [T].

**NexoPOS**. Repo: https://github.com/Blair2004/NexoPOS
- Litsenziya: GPL-3.0 (yadro). Stek: Laravel, Vue, Tailwind, PHP 8.2+, MariaDB/MySQL. 1 325 yulduz, push 2026-12-28 [T].
- Oflayn: aniq aytilmagan. Windows nashri mahalliy SQLite bilan ishlaydi, LAN'dagi boshqa kompyuterlar unga mijoz sifatida ulanadi [T]. Bu "mahalliy server" modeli, haqiqiy oflayn-birinchi emas [N].
- Ko'p do'kon: alohida MultiStore moduli (marketplace) orqali. Narxi ko'rsatilmagan [T].
- Qurilmalar: Nexo Print Server orqali Windows'da ESC/POS chop etish. Tarozi shtrix-kodi yadroda bor [T].
- Biznes modeli: ochiq yadro, pullik modullar, bulutli hosting, Windows ilovalari [T]. Bu bizga ham mos keladigan model haqida o'ylash uchun foydali misol.

**uniCenta oPOS**. Asosiy joyi SourceForge: https://sourceforge.net/projects/unicentaopos/ (GitHub'da faqat eski norasmiy nusxalar bor).
- Litsenziya: GPL-3.0 (SourceForge ro'yxatida LGPLv3 va Public Domain ham bor) [T: SourceForge].
- Stek: Java (Swing), JDBC orqali Derby, MySQL, HSQLDB, PostgreSQL [T].
- Faollik: SourceForge sahifasi 2025-08-10 da yangilangan. U "v5.0 is the latest community release" deydi, sotuvchi saytida 5.4.0 bor [T]. Ya'ni community versiyasi amalda muzlatilgan, yangi versiyalar tijoriy [N].
- Oflayn: to'liq mahalliy (o'rnatilgan DB). v5.0 dan Java va DB server talab qilinmaydi [Y: SourceForge yangiliklari].
- Qurilmalar: Epson/Star printerlar, shtrix-kod skaneri, tarozi, mijoz displeyi, magnit karta, oshxona displeyi [T].
- E'tiborli: chakana va restoran ekranlari, ko'p joyli inventar, 50+ hisobot, rollar (Admin/Manager/Clerk/Guest) [T].

**Chromis POS**. Repo: https://github.com/ChromisPos/ChromisPOS. Litsenziya: GPL-3.0-or-later (`licensing/Chromis POS Notice.txt`). Repoda root LICENSE yo'q, shuning uchun GitHub litsenziyani aniqlamaydi [T]. Java, 24 yulduz, oxirgi commit 2025-08-01 [T]. uniCenta'dan ajralgan fork [Y]. Mahalliy DB, Java 11 [Y]. Mijoz displeyi, sodiqlik, sovg'a kartasi bor [Y: SourceForge, LinuxLinks]. Alohida `ChromisKitchenScreen` repo bor (32 yulduz, 2018 dan beri o'zgarmagan) [T].

**Dolibarr TakePOS**. Repo: https://github.com/Dolibarr/dolibarr (`htdocs/takepos`)
- Litsenziya: GPL-3.0 [T]. Stek: PHP, MySQL/PostgreSQL. 8 016 yulduz. `htdocs/takepos` ga oxirgi commit 2026-12-27 [T].
- Oflayn: yo'q, Dolibarr veb-serveri kerak (bir kompyuterda mahalliy o'rnatish mumkin) [N].
- Qurilmalar: Dolibarr 24.0.1+ uchun yangi usul (tarozi, mijoz displeyi, tortma). Eski "TakePOS connector" eskirgan deb belgilangan. ESC/POS qo'llab-quvvatlashi haqida wiki o'zi bilan zid gapiradi [Y: wiki.dolibarr.org]. Mijoz displeyi va kengaytirilgan shtrix-kodlar (20 prefiksli tarozi kodi) Dolistore'da pullik modul [Y].

**Floreant POS**. Repo: https://github.com/floreantpos/floreantpos (`floreantpos-2.0` tarmog'i)
- Litsenziya: MRPL 1.2, ya'ni "Mozilla Public License 1.1 with a permitted attribution clause", OROCUBE LLC [T: LICENSE]. SPDX ro'yxatida yo'q (GitHub NOASSERTION ko'rsatadi).
- Stek: Java, Maven, launch4j (Windows exe). O'rnatilgan Derby, MySQL yoki PostgreSQL [T/Y]. 20 yulduz, oxirgi commit 2026-12-02 [T].
- Yo'nalish: restoran (oshxona printeri va displeyi, stollar), tortmani biriktirish va solishtirish, internetsiz ishlaydi [Y: sourceforge wiki, sharhlar].

**Tryton (sale_point moduli)**. Rasmiy oyna: https://github.com/tryton/tryton (asosiy repo Heptapod'da). Litsenziya: GPL-3.0-or-later (`trytond/COPYRIGHT`). GitHub litsenziyani aniqlamaydi [T]. Python, 252 yulduz, push 2026-12-26. `modules/sale_point` ga oxirgi commit 2026-10-15 [T]. Bu ERP ichidagi chakana savdo moduli: server shart, maxsus kassa UI yoki qurilmalar haqida ma'lumot topilmadi [N]. Bizga amaliy foydasi kam.

**Medusa POS**. Medusa o'zi: https://github.com/medusajs/medusa. MIT (Enterprise Edition qismi bundan mustasno), TypeScript, 37 940 yulduz [T]. `medusajs/pos-starter` repo topilmadi (404) [T]. Mavjud POS'lar:
- https://github.com/Agilo/medusa-pos-starter: MIT, Expo/React Native, 126 yulduz, push 2026-01-28. Medusa Admin API'ga HTTPS orqali to'g'ridan-to'g'ri ulanadi, ya'ni oflayn yo'q. Telefon kamerasi bilan shtrix-kod o'qiydi [T].
- https://github.com/narisolutions/medusa-pos: Apache-2.0, React + Tauri 2, 38 yulduz, push 2026-12-25. Faol ishlanmoqda, backend kerak [T].

### 1.2 Yangi va e'tiborli oflayn yoki desktop loyihalar (GitHub qidiruvi)

| Repo | Litsenziya | Stek | Yulduz | Oxirgi push | Nima uchun qiziq |
|---|---|---|---|---|---|
| https://github.com/FreeOpenSourcePOS/FloCafe | MIT | TypeScript (desktop + veb), SQLite | 256 | 2026-12-28 | Oflayn-birinchi kafe POS: buyurtma, chek, inventar va zaxira nusxa mahalliy SQLite'da. Oshxona displeyi va chop etish internetsiz ishlaydi [T]. `v2-cafe` tarmog'imiz uchun foydali |
| https://github.com/tngoman/Store-POS | **Litsenziya yo'q** | Electron 33 + React + Express + SQLite (sql.js) | 1 064 | 2026-10-25 | Standalone / Network Server / Network Terminal rejimlari (LAN), kechiktirilgan sotuv (hold/resume), xodim ruxsat bayroqlari [T]. Litsenziyasi yo'q, ya'ni barcha huquqlar himoyalangan |
| https://github.com/elrizwiraswara/flutter_pos | MIT | Flutter, SQLite va Firestore | 227 | 2026-11-20 | SQLite birinchi, oflayn amallar `QueuedActions` navbatiga yoziladi va qayta urinadi. USB/BT/BLE/tarmoq orqali termal chek (58/72/80 mm) [T]. Bizning outbox'ga o'xshash, lekin oddiyroq |
| https://github.com/bailabs/tailpos | GPL-3.0 | React Native (ERPNext uchun) | 674 | 2022-10-12 | Tarixiy "offline first" ERPNext POS, to'xtagan [T] |
| https://github.com/Posnic/POS | AGPL-3.0 | JS, desktop + mobil | 67 | 2026-12-28 | Desktop oflayn sotadi. README'da "submitted print job alone does not confirm paper output" degan ogohlantirish bor [T] |
| https://github.com/Raktim94/shopretto | AGPL-3.0 | TypeScript, Docker Compose | 49 | 2026-12-28 | Do'kondagi bitta mashinada server, LAN'dagi qurilmalar brauzer orqali ulanadi. Mijoz qarzi (customer credit) bor [T] |
| https://github.com/lakasir/lakasir | GPL-3.0 | PHP | 936 | 2026-12-27 | Oddiy veb POS [T] |
| https://github.com/frappe/books | AGPL-3.0 | TypeScript, Electron + SQLite | 5 018 | 2026-10-02 | Oflayn desktop buxgalteriya. POS funksiyasi borligi [N] |
| https://github.com/vergil-lai/print-bridge | Apache-2.0 | Rust + Tauri | 248 | 2026-12-23 | POS emas, mahalliy chop etish agenti: xom ESC/POS/TSPL/ZPL, har printerga ketma-ket navbat, oxirgi vazifalar jurnali, printerlarni sanab chiqish [T]. Arxitektura g'oyasi uchun foydali |

## 2. Taqqoslash jadvali

"Oflayn" ustuni: **To'liq** = serversiz ishlaydi va sinxron ixtiyoriy; **Qisman** = server bilan boshlanadi, keyin uzilishga chidaydi; **Mahalliy server** = do'kon ichida server kerak (bitta mashinada bo'lishi mumkin); **Yo'q** = doimiy server/internet kerak.

| Loyiha | SPDX (repo) | Stek | Oxirgi faollik | Yulduz | Oflayn | Ko'p do'kon | ESC/POS | Tarozi | Mijoz displeyi | Tortma | Sinxron modeli |
|---|---|---|---|---|---|---|---|---|---|---|---|
| **Bari Biz! (biz)** | yopiq | Rust+Slint, SQLite, Go+PG, Flutter | faol | – | To'liq | Server tenant (filial tasdiqlanmadi) | Ha (spooler/USB, TSPL) | Tarozi shtrix-kodi (`weight.rs`) | Yo'q | Ha (kodda bor) | Outbox, UUID v7, idempotent push |
| Odoo CE POS | LGPL-3.0 | Python, PG, JS | 2026-12-28 | 56 719 | Qisman (sessiya onlayn ochiladi) | Ha | ePOS / IoT | IoT kerak (Enterprise [Y]) | Ha | IoT orqali [N] | Server markaz, oflayn navbat |
| ERPNext POS | GPL-3.0 | Python, MariaDB | 2026-12-18 (POS) | 42 559 | Yo'q (v13 dan beri) [Y] | Ha | [N] | [N] | [N] | [N] | Server, terminallar orasida Event Streaming |
| POS Awesome V15 | GPL-3.0 | Vue/TS, ERPNext ustida | 2026-12-26 | 124 (asl repo 525) | Qisman (IndexedDB, navbat) | ERPNext orqali | QZ Tray orqali | Shtrix-kod | Ha | Ha (QZ) | Navbat, so'rov ID bilan idempotent |
| POSNext | AGPL-3.0 | Vue, ERPNext ustida | 2026-12-24 | 180 | Qisman (PWA) | Ko'p ombor | Jim chop etish [N] | [N] | Rejada | [N] | Mahalliy saqlab keyin yuklash |
| OSPOS | MIT + footer sharti | PHP, CI4, MySQL | 2026-12-27 | 4 575 | Yo'q | Stock location [N] | Brauzer orqali | Yo'q [N] | Yo'q [N] | [N] | Yagona server |
| NexoPOS | GPL-3.0 | Laravel, Vue | 2026-12-28 | 1 325 | Mahalliy server (Windows nashri) | Pullik modul | Nexo Print Server | Shtrix-kod | [N] | [N] | Yagona server, LAN mijozlar |
| uniCenta oPOS | GPL-3.0 (SF) | Java Swing, JDBC | SF 2025-08-10 | – | To'liq | Ko'p joyli inventar | Ha (Epson/Star) | Ha | Ha | Ha [Y] | Umumiy DB (MySQL/PG) |
| Chromis POS | GPL-3.0-or-later | Java | 2025-08-01 | 24 | To'liq | [N] | Ha [Y] | [N] | Ha [Y] | [N] | Umumiy DB |
| Dolibarr TakePOS | GPL-3.0 | PHP | 2026-12-27 | 8 016 | Mahalliy server | Ha (ERP) | Zid ma'lumot [Y] | Ha (24.0.1+) [Y] | Pullik modul [Y] | Ha [Y] | Yagona server |
| Floreant POS | MRPL-1.2 (SPDX emas) | Java, Derby | 2026-12-02 | 20 | To'liq | [N] | Ha [Y] | [N] | Oshxona displeyi | Ha [Y] | Umumiy DB |
| Tryton sale_point | GPL-3.0-or-later | Python | 2026-10-15 (modul) | 252 | Yo'q | Ha (ERP) | [N] | [N] | [N] | [N] | Server |
| Medusa POS (Agilo) | MIT | React Native | 2026-01-28 | 126 | Yo'q | Sales channel/location | Yo'q [N] | Yo'q | Yo'q | Yo'q | To'g'ridan-to'g'ri Admin API |
| FloCafe | MIT | TS, SQLite | 2026-12-28 | 256 | To'liq | [N] | Ha [N] | [N] | Oshxona displeyi | [N] | Mahalliy, bulut [N] |
| flutter_pos | MIT | Flutter, SQLite/Firestore | 2026-11-20 | 227 | To'liq | Yo'q | Ha (BT/USB/tarmoq) | Yo'q | Yo'q | [N] | QueuedActions + Firestore |

Asosiy kuzatuv: "to'liq oflayn + egasi uchun bulut + mobil ilova + qat'iy idempotent sinxron" kombinatsiyasi ochiq kodda deyarli yo'q. Odoo/ERPNext olamida bu POS Awesome va POSNext kabi qo'shimchalar bilan qisman yopiladi, lekin baribir brauzer saqlovchisiga (IndexedDB) tayanadi. Brauzer bu ma'lumotni o'chirib yuborishi mumkin (Odoo'da 2 GB chegara va eng eski ma'lumot o'chirilishi aytilgan).

## 3. Bizga olsa arziydigan g'oyalar

Hajm: **S** = bir necha kun, **M** = 1-3 hafta, **L** = bir oydan ko'p. "Hozir" ustuni repoda tez `grep` bilan tekshirildi. Kod chuqur o'qilmadi, shuning uchun "yo'q" degani "topilmadi" degani. `pos-global.md` va `pos-uzbekistan.md` dagi tavsiyalar (min/max, PO, sodiqlik, raqamli chek, kassa harakatlari va h.k.) bu yerda takrorlanmagan.

| # | G'oya (manba) | Hozir bizda | Arxitekturaga qanday tushadi | Hajm |
|---|---|---|---|---|
| 1 | **Ko'r-ko'rona Z yopish** (OCA `pos_blind_session_closing`): kassir naqd pulni sanaydi, lekin kutilgan summani ko'rmaydi. Farqni faqat egasi ko'radi | `z_close_screen.slint` kassirga "Tortmada bo'lishi kerak (kutilgan)" summani ko'rsatadi | Do'kon sozlamasi `z_blind_close`. Yoqilganda kassir faqat sanagan summani kiritadi. Farq Z-hisobotda, Telegram Z xabarida va egasining PIN ekranida chiqadi. `shift_close` DTO o'zgarmaydi, chunki sanalgan va kutilgan summa allaqachon bor [N]. Bu kassirni "kutilgan summaga moslab" sanashdan saqlaydi | S |
| 2 | **Bir mahsulotga bir nechta shtrix-kod** (OCA `pos_product_multi_barcode`): bitta ichimlikning har xil ta'minotchi yoki eski/yangi qadoq kodi | `products.barcode` UNIQUE va bitta `pack_barcode` | Yangi `product_barcodes(barcode UNIQUE, product_id, is_pack)` jadvali. Qidiruv avval shu jadvalga qaraydi. Sinxron uchun `product_upsert` DTO'ga ixtiyoriy `extra_barcodes` qo'shiladi (eski kassalar e'tiborsiz qoldiradi). Server va mobil ham yangilanadi | M |
| 3 | **Narx ro'yxati / ulgurji narx** (Odoo pricelist): mijoz guruhi yoki miqdor chegarasiga qarab narx | `pricelist/ulgurji/wholesale` topilmadi | `price_rules(product_id yoki kategoriya, min_qty, customer_group, price)`. Nasiya mijoziga guruh beriladi. Savatda qoida deterministik qo'llanadi, `sale_items.unit_price` snapshot bo'lib qoladi (foyda hisobi buzilmaydi). Qoidalar `product_upsert` kabi sinxronlanadi. Kassir `cost_price`ni baribir ko'rmaydi | M |
| 4 | **Mijoz displeyi** (Odoo ikkinchi ekran, POS Awesome oflayn snapshot bilan): xaridor savat va jamini ko'radi | `customer_display` faqat chek matnida uchraydi | Arzon yo'l: 2 qatorli VFD displeyni USB-COM orqali boshqarish (`serialport` bor, buyruqlar oddiy). Keyingi qadam: monoblokda ikkinchi LCD bo'lsa, ikkinchi Slint oynasi. `pos-global.md` #10 bilan bir xil g'oya, bu yerda VFD varianti qo'shildi. Avval egasining apparatini tekshirish kerak | S (VFD) / M (LCD) |
| 5 | **Printer haqiqiy holatini so'rash** (Posnic: "submitted job ≠ paper output"; PrintBridge: har printerga ketma-ket navbat va vazifa jurnali) | Spooler va USB transport bor. DLE EOT holat so'rovi topilmadi | `usb` transportda ESC/POS `DLE EOT n` bilan qog'oz tugagan yoki qopqoq ochiqligini tekshirish. Spooler rejimida printer holatini o'qish (`GetPrinterW` status). "Chek chiqmadi, qayta chop etish" tugmasi va oxirgi N vazifa jurnali. Chop etish xatosi sotuvni hech qachon bloklamasligi kerak (barqarorlik qoidasi) | S-M |
| 6 | **Yagona qoldiq harakati jurnali** (uniCenta "stock diary", Odoo `stock.move`): har harakat uchun oldingi va keyingi qoldiq, sabab va xodim | Harakatlar `sale_items`, `stock_intakes`, `stock_writeoffs`, inventarizatsiya bo'yicha tarqalgan | 1-qadam (S): SQL VIEW (UNION ALL), egasi uchun "bu tovar qayerga ketdi" ekrani (mobil va Ombor). 2-qadam (M): alohida `stock_moves` jadvali, har mutatsiya tranzaksiyasi ichida yoziladi | S / M |
| 7 | **Savatdan o'chirilgan qatorlar auditi** (OCA `pos_order_remove_line`, ogohlantirish bilan): skanerlangan, keyin to'lovdan oldin o'chirilgan tovarlar | Topilmadi [N] | O'chirish hodisasi mahalliy jurnalga yoziladi (kassir, vaqt, tovar, summa). Z-hisobotda "o'chirilgan qatorlar: N ta / summa". Egasiga anomaliya ogohlantirishi (`pos-global.md` #14) bilan bog'lanadi. Naqd pul bilan bog'liq o'g'irlikning klassik usulini ko'rsatadi | S |
| 8 | **Chek bo'yicha to'liq qaytarish bir tugmada** (OCA `pos_full_refund`) va chekni QR/raqam bilan topish | Qaytarish bor (57 faylda refund/vozvrat), lekin bir tugmali to'liq qaytarish va chekdagi QR bo'yicha qidiruv tekshirilmadi [N] | Chekda sotuv UUID'ining qisqa kodi yoki QR. Skanerlanganda qaytarish oynasi barcha qatorlar bilan ochiladi. Fiskal qaytarish masalasi `pos-uzbekistan.md` da yozilgan | S |
| 9 | **Rollarga mayda ruxsatlar** (uniCenta rollari, Store-POS ruxsat bayroqlari, POS Awesome supervayzer): chegirma, qaytarish, narxni o'zgartirish, tortmani ochish | `staff.role` faqat `kassir/omborchi/egasi`. Ayrim amallar egasining PIN'i bilan himoyalangan | `staff_permissions` (rol yoki xodim bo'yicha bayroqlar), mavjud "egasi PIN" oqimiga ulanadi. Sinxronda `staff` DTO kengayadi | M |
| 10 | **Aksiya qoidalari** (Odoo loyalty/promo, POS Awesome "buy X get Y", NexoPOS kuponlar): masalan "1 blok olsa 1 dona bepul", "2 dona = X so'm" | Chegirma bor, qoida mexanizmi topilmadi | Qoidalar serverda yoki mobilda yaratiladi va kassaga sinxronlanadi. Savatda oflayn deterministik hisoblanadi. Har qatorga chegirma snapshot yoziladi. Oflayn suiiste'molga yo'l bermaslik uchun kupon yoki ball sarfi alohida masala (`pos-global.md` #7) | M-L |
| 11 | **To'plam/kombo** (Odoo combo): sovg'a to'plami, bitta narx, komponentlar qoldiqdan ayiriladi | Topilmadi | `product_components(parent, child, qty)`. Sotuvda komponentlar dona sifatida ayiriladi, `unit_cost` komponentlar yig'indisidan snapshot qilinadi | M |
| 12 | **Narx kiritilgan tarozi shtrix-kodi** (OCA `pos_barcode_rule_priced...`): ba'zi tarozilar kodga og'irlikni emas, narxni yozadi | `weight.rs` tarozi kodini tahlil qiladi. Narx varianti borligi tekshirilmadi | Prefiks sozlamasi (masalan 22 = og'irlik, 23 = narx). Narx variantida grammni narxdan qaytarib hisoblash | S |
| 13 | **Kafe rejimi uchun** (FloCafe, Floreant, Chromis Kitchen Screen): stollar, oshxona displeyi, kategoriya bo'yicha printerga yo'naltirish | Faqat `v2-cafe` tarmog'ida | Asosiy (`main`) tarmoqqa tegmaydi. `v2-cafe` uchun FloCafe (MIT) eng yaxshi namuna, chunki uning g'oyalari va hatto kodi ham litsenziya bo'yicha ochiq (lekin u TypeScript, bizga to'g'ridan-to'g'ri ko'chmaydi) | L |
| 14 | **Bog'liqliklar litsenziyasini CI'da tekshirish** (bu loyihalardan emas, 4-bo'limdan kelib chiqadi) | `deny.toml` yo'q | `cargo deny check licenses` (Rust), `go-licenses` (Go), Flutter uchun `flutter pub deps` ro'yxati. GPL/AGPL bog'liqlik qo'shilsa CI to'xtaydi. `THIRD_PARTY_NOTICES` faylini avtomatik yaratish | S |

Allaqachon bizda bor va boshqalarda ham uchraydigan narsalar (bularni qayta qilish shart emas): kechiktirilgan savat (`held_carts`), kassa kirim/chiqimi (`cash_ops`), tarozi shtrix-kodi, yaroqlilik muddati, inventarizatsiya, kassir PIN, LAN sinxron serveri (Store-POS'ning Server/Terminal rejimiga o'xshaydi), so'rov ID bilan idempotent qayta yuborish (POS Awesome'dagi yondashuv bizning UUID v7 + `ON CONFLICT DO NOTHING` bilan bir xil). Shuni ham aytish kerak: Odoo yangi sessiyani oflayn ocholmaydi, biz esa smenani oflayn ochamiz. Bu sotuvda ishlatsa bo'ladigan ustunlik.

## 4. Kodni qayta ishlatish: huquqiy eslatmalar

Bizning mahsulot yopiq kodli, tijoriy va do'konlarga `.exe` sifatida tarqatiladi, ya'ni "distribution" sodir bo'ladi. Server (Go) bilan foydalanuvchilar tarmoq orqali ishlaydi. Huquqiy maslahat emas.

### 4.1 Litsenziyalar bo'yicha qoida

| Litsenziya | Loyihalar | Biz uchun ma'nosi |
|---|---|---|
| **GPL-3.0 / GPL-3.0-or-later** | ERPNext, POS Awesome, NexoPOS, Dolibarr, uniCenta, Chromis, Tryton, lakasir, tailpos | Kodni (hatto qayta yozilgan yoki boshqa tilga "tarjima" qilingan bo'lagini) `.exe` ga qo'shsak, butun birlashgan dastur GPL bo'lishi va manba kodi xaridorlarga berilishi shart. Bu bizning modelga zid. **Ko'chirmaymiz.** |
| **AGPL-3.0** | OCA/pos, POSNext, Posnic, ShopRetto, Frappe Books | GPL kabi, qo'shimcha ravishda tarmoq orqali foydalanish ham manbani ochishni talab qiladi. Ya'ni Go serverimizga qo'shilsa ham majburiyat paydo bo'ladi. **Umuman tegmaymiz**, hatto server tomonda ham. |
| **LGPL-3.0** | Odoo Community | Kutubxona sifatida alohida bog'lash mumkin (shartlar bilan). Lekin uning kodi bizning Rust/Go fayllarga ko'chirilsa, o'sha qism LGPL bo'lib qoladi va o'zgartirilgan versiyani ochish kerak bo'ladi. Odoo'dan kod ko'chirmaymiz. Odoo Enterprise qismlari umuman ochiq emas. |
| **MPL 1.1 asosidagi MRPL 1.2** | Floreant | Fayl darajasidagi copyleft va atribusiya sharti. O'zgartirilgan fayllar ochiq qolishi kerak. SPDX'da yo'q, nostandart litsenziya. Xavfli, ishlatmaymiz. |
| **MIT + qo'shimcha shart** | OSPOS | Footer (versiya va opensourcepos.org) har sahifada ko'rinishi va o'zgarmasligi shart. Bu oddiy MIT emas. Kodni olsak, interfeysimizda ularning belgisi bo'lishi kerak bo'ladi. Amalda olmaymiz. |
| **MIT** | FloCafe, flutter_pos, Agilo medusa-pos-starter, Medusa (EE papkasidan tashqari) | Ko'chirish mumkin, sharti: mualliflik va litsenziya matni bizning "uchinchi tomon litsenziyalari" ro'yxatida saqlanadi. |
| **Apache-2.0** | PrintBridge, narisolutions/medusa-pos | MIT kabi, qo'shimcha ravishda LICENSE va NOTICE saqlanadi, o'zgartirilgan fayllarda o'zgarish qayd etiladi. Patent granti bor. |
| **Litsenziya yo'q** | Store-POS | Barcha huquqlar muallifda. Kodni olib bo'lmaydi, faqat g'oya. |

### 4.2 Amaliy qoidalar

1. **G'oya, funksiya ro'yxati, ish oqimi va UX konsepsiyasi** (masalan "ko'r-ko'rona Z yopish", "narx ro'yxati") mualliflik huquqi bilan himoyalanmaydi. Ularni o'z spetsifikatsiyamiz bo'yicha qayta yozish mumkin [Y: umumiy huquqiy tamoyil, mamlakatga qarab farq qilishi mumkin].
2. **Kod, SQL sxema matni, tarjima satrlari (`.po`), ikonkalar, rasmlar va hujjat matni** GPL/AGPL loyihalardan olinmaydi. Ma'lumotlar bazasi sxemasini "ilhom" sifatida ko'rish mumkin, lekin nusxa ko'chirib bo'lmaydi.
3. **Toza xona (clean-room) odati:** GPL kodni ochib qo'yib, xuddi shu modulni yozmaslik kerak. Avval o'zimizning qisqa spetsifikatsiyamizni yozamiz, keyin kodlaymiz. AI yordamchilariga ham "X loyihadan ko'chir" deb topshiriq bermaymiz.
4. MIT/Apache kodini olsak: fayl boshida manbani yozamiz va `THIRD_PARTY_NOTICES` ga qo'shamiz.
5. Bu hujjatdagi g'oyalarning hech biri kod ko'chirishni talab qilmaydi.

### 4.3 O'z bog'liqliklarimiz (yon natija, muhim)

- **Slint** (`desktop/Cargo.lock`: 1.19.0) uch litsenziyada tarqatiladi: GPLv3, Royalty-free 2.0 yoki Commercial. Yopiq kodli desktop ilova uchun Royalty-free mos keladi, **lekin u atribusiya talab qiladi**: (a) ilovaning yuqori menyusidan ochiladigan "About" oynasida `AboutSlint` vidjeti (bunday oyna bo'lmasa splash ekranda) yoki (b) ochiq veb-sahifada Slint belgisi [T: LicenseRef-Slint-Royalty-free-2.0.md]. `desktop/ui`, `desktop/src` va `web/src` da `AboutSlint` yoki Slint belgisi **topilmadi**. Tuzatish: Sozlamalar yoki "Dastur haqida" oynasiga `AboutSlint` qo'yish yoki landing sahifaga belgi qo'yish (S).
- Royalty-free litsenziya **embedded tizimlarni istisno qiladi** ("a computer system designed to perform a specific task within a larger mechanical or electrical system"). Desktop esa "general-purpose computer (PC or notebook)" da ishlovchi dastur deb ta'riflangan [T]. Windows 10 monoblok odatiy shaxsiy kompyuter bo'lgani uchun bizning holat desktop deb qaralishi ehtimoli katta, lekin bu talqin masalasi [N]. Agar biz kelajakda monoblokni dastur bilan birga "kassa apparati" sifatida sotsak, Slint bilan aniqlashtirish yoki Commercial litsenziya kerak bo'lishi mumkin.
- **serialport** 4.10.1: MPL-2.0 [T: crate Cargo.toml]. O'zgartirmasdan ishlatish mumkin. Binar tarqatilganda MPL fayllarining manbasi qayerdan olinishini xabar qilish kerak (`THIRD_PARTY_NOTICES` dagi havola yetarli) [Y: MPL-2.0 3.2-band].
- Qolgan asosiy crate'lar (rusqlite, tokio, reqwest, serde, uuid, windows) MIT/Apache [N: bu tadqiqotda bittalab tekshirilmadi]. 3-bo'limdagi 14-tavsiya (CI'da `cargo deny`) buni avtomatik nazorat qiladi.

## 5. Halol xulosa: bulardan biri bizning stekni almashtira olarmidi?

**Qisqa javob: yo'q, kamida bizning talablar to'plami bilan emas.** Ba'zi alohida qismlarda esa "ha, agar talablar boshqacha bo'lsa".

- **Odoo Community + POS** eng kuchli nomzod. U ko'p do'kon, inventar, narx ro'yxatlari, sodiqlik va mijoz displeyini beradi, blok/dona esa o'lchov birliklari va qadoqlar bilan qisman yopiladi [N]. Lekin: (1) brauzer POS, sessiya onlayn ochiladi, oflayn ma'lumot brauzer saqlovchisida, Odoo o'zi buni qisqa muddatli yechim deydi; (2) tarozi IoT talab qiladi, IoT esa forum ma'lumotiga ko'ra Enterprise [Y]; (3) Python/PostgreSQL server kerak (har do'konda yoki bulutda), past quvvatli monoblokda brauzer va server birga og'ir ishlaydi [N]; (4) O'zbekiston fiskal, Asl Belgisi va o'zbekcha nasiya oqimlarini baribir o'zimiz yozishimiz kerak bo'lardi; (5) Odoo'ning LGPL kodini o'zgartirsak, o'zgarishlarni ochishimiz kerak. Stabil internetli va ERP istaydigan o'rta biznes uchun Odoo maqbul tanlov bo'lardi. Internet uziladigan kichik ichimlik do'koni uchun esa bizning to'liq oflayn yondashuv aniq ustun.
- **ERPNext + POS Awesome/POSNext**: oflayn faqat qo'shimcha modul orqali, u ham brauzerga tayanadi. Bundan tashqari GPL/AGPL, ERPNext serveri og'ir. Mos emas.
- **OSPOS, NexoPOS, Dolibarr, lakasir**: PHP veb-server modeli. Monoblokka XAMPP kabi mahalliy server o'rnatib "oflayn" qilish mumkin, lekin bulut sinxroni, mobil ilova va idempotent hodisalar yo'q. Mos emas.
- **uniCenta, Chromis, Floreant**: haqiqiy mahalliy desktop, qurilmalar bilan yaxshi ishlaydi. Lekin GPL (Floreant: MRPL), eski Java Swing UI (1024x768 sensorli dizaynimizdan uzoq), egasi uchun bulut va Telegram yo'q, uniCenta community versiyasi esa amalda muzlagan. Fork qilsak GPL majburiyati butun mahsulotga o'tardi. Mos emas.
- **Medusa POS**: doimiy onlayn backend kerak, chakana do'kon kassasi emas. Mos emas.
- **FloCafe (MIT)**: oflayn-birinchi va litsenziyasi qulay, lekin kafe yo'nalishida va TS/Electron yoki veb (bizning "WebView yo'q" qoidamizga zid). `v2-cafe` uchun g'oya manbai sifatida foydali, asos sifatida emas.

Narx tomoni (baho, [N]): tayyor ERP'ga asoslansak boshlang'ich ish tezroq bo'lardi, lekin keyin oflayn ishonchlilik, sensorli UI, o'zbek domeni (blok/dona, nasiya, Asl Belgisi, fiskal) va litsenziya cheklovlari uchun sarflangan vaqt bu tejamni yeb qo'yardi. Rust + Slint + SQLite outbox + Go sinxron tanlovi bizning asosiy farqimiz (to'liq oflayn, bitta native `.exe`, kuchsiz apparatda tez ishlash) bilan to'g'ri keladi. Ochiq kodli loyihalardan eng katta foyda kod emas, **funksiya g'oyalari** (3-bo'lim) va **litsenziya intizomi** (4-bo'lim).

## 6. Noaniqliklar

- Odoo 18 POS oflayn xatti-harakati rasmiy POS hujjatidan emas, forum javobidan olindi. IoT faqat Enterprise'da ekanligi ham forumdan.
- ERPNext v13 da oflayn olib tashlangani forum va blog manbalariga asoslangan, rasmiy release note o'qilmadi.
- uniCenta'ning oxirgi versiyasi (5.0 community va 5.4.0 sotuvchi saytida) va litsenziyasi faqat SourceForge'dan olindi. 5.x tijoriy litsenziyasi o'qilmadi.
- Chromis, Floreant va Dolibarr qurilma imkoniyatlari asosan uchinchi tomon kataloglaridan olingan.
- Bizning kod faqat `grep` bilan tekshirildi. "Topilmadi" degani "yo'q" degani emas.
- Slint'ning "embedded" istisnosi bizning monoblokka tegishli emasligi bizning talqinimiz, Slint tasdiqlamagan.

## Manbalar

- GitHub API (`gh api repos/<owner>/<repo>`), 2026-12-28: odoo/odoo, frappe/erpnext, ucraft-com/POS-Awesome, defendicon/POS-Awesome-V15, BrainWise-DEV/POSNext, opensourcepos/opensourcepos, Blair2004/NexoPOS, ChromisPos/ChromisPOS, Dolibarr/dolibarr, floreantpos/floreantpos, tryton/tryton, medusajs/medusa, Agilo/medusa-pos-starter, narisolutions/medusa-pos, OCA/pos, FreeOpenSourcePOS/FloCafe, tngoman/Store-POS, elrizwiraswara/flutter_pos, bailabs/tailpos, Posnic/POS, Raktim94/shopretto, lakasir/lakasir, frappe/books, vergil-lai/print-bridge, serialport/serialport-rs
- Odoo LICENSE: https://github.com/odoo/odoo/blob/master/LICENSE ; POS manifesti: https://github.com/odoo/odoo/blob/master/addons/point_of_sale/__manifest__.py
- Odoo POS hujjati: https://www.odoo.com/documentation/18.0/applications/sales/point_of_sale.html
- Odoo POS qurilmalari: https://www.odoo.com/documentation/18.0/applications/sales/point_of_sale/pos_hardware.html
- Odoo IoT: https://www.odoo.com/documentation/18.0/applications/general/iot.html
- Odoo umumiy oflayn rejim: https://www.odoo.com/documentation/20.0/applications/general/offline_mode.html
- Odoo forum, POS oflayn mexanizmi: https://www.odoo.com/forum/help-1/whats-the-mechanism-of-pos-offline-283217
- Odoo forum, IoT va Community: https://www.odoo.com/forum/pomoc-1/connect-odoo-windows-viot-with-restaurant-pos-community-edition-268469 (sk_SK nusxasi)
- OCA/pos modullari (18.0): https://github.com/OCA/pos/tree/18.0
- ERPNext POS hujjati: https://docs.frappe.io/erpnext/user/manual/en/point-of-sales
- ERPNext v13 oflayn: https://discuss.frappe.io/t/offline-pos-in-version-13/64964 ; https://www.clefincode.com/blog/extra-notes-for-you/en/solving-offline-erp-challenges-with-a-custom-erpnext-synchronization-solution
- POS Awesome V15 README: https://github.com/defendicon/POS-Awesome-V15
- POSNext README: https://github.com/BrainWise-DEV/POSNext
- OSPOS LICENSE: https://github.com/opensourcepos/opensourcepos/blob/master/LICENSE
- NexoPOS README: https://github.com/Blair2004/NexoPOS
- uniCenta SourceForge: https://sourceforge.net/projects/unicentaopos/
- Chromis litsenziya izohi: https://github.com/ChromisPos/ChromisPOS/tree/master/licensing ; SourceForge: https://sourceforge.net/projects/chromispos ; https://www.linuxlinks.com/chromis-pos-commercial-grade-free-open-source-point-sale-software/
- Dolibarr TakePOS wiki: https://wiki.dolibarr.org/index.php/Module_Point_of_sale_(TakePOS) ; Dolistore modullari: https://www.dolistore.com/en/modules/1661-TakePOS-Customer-Display.html , https://www.dolistore.com/en/modules/2052-Advanced-Barcodes-for-TakePOS.html
- Floreant LICENSE: https://github.com/floreantpos/floreantpos ; wiki: https://sourceforge.net/p/floreantpos/wiki/Home/
- Tryton sale_point: https://github.com/tryton/tryton/tree/main/modules/sale_point
- Slint litsenziyasi: https://github.com/slint-ui/slint/blob/master/LICENSE.md ; Royalty-free 2.0 matni: https://github.com/slint-ui/slint/blob/master/LICENSES/LicenseRef-Slint-Royalty-free-2.0.md
- GPL FAQ: https://www.gnu.org/licenses/gpl-faq.html ; AGPL-3.0: https://www.gnu.org/licenses/agpl-3.0.html ; LGPL-3.0: https://www.gnu.org/licenses/lgpl-3.0.html ; MPL-2.0: https://www.mozilla.org/en-US/MPL/2.0/
