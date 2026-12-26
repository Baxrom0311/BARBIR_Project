# Kassirlar, smenalar va hisobot topshirish: qo'llanma

Bu hujjat do'kon egasi va kassirlar uchun, hamda keyingi dasturchi uchun qisqa tavsif. Aniq texnik kelishuv: `docs/superpowers/specs/2026-12-20-cashier-shifts-design.md`.

## Egasi nima qiladi (birinchi marta)
1. Dasturni oching, PIN-kodingizni kiriting. Egasi to'g'ri **Ombor** ga o'tadi (smenasiz, sotmaydi).
2. **Ombor → Xodimlar**: "+ Yangi xodim" bosing, ism yozing, rolini tanlang (Kassir yoki Omborchi), "Bo'sh PIN taklif qil" bosing yoki o'zingiz 4 raqam yozing. Har kimning PINi boshqacha bo'lishi shart: tizim PINdan kim kirganini taniydi.
3. Xodim boshqa kassada ham o'z PINi bilan kira oladi (xodimlar server orqali hamma kassaga tarqaladi).

## Kassir nima qiladi
1. Dasturni oching, **o'z PINini** kiriting (ism tanlanmaydi).
2. Smena oynasi chiqadi:
   * **Oldingi smenasi yopilmagan bo'lsa**, avval tortmadagi pulni sanab o'sha smenani yopadi (Z-hisobot chop etiladi).
   * Keyin tortmadagi pulni sanab **yangi smenani ochadi** (shu summa boshlang'ich pul).
   * Boshqa kassirning unutilgan smenasi ko'rinsa, "Smenani yopish (sanalmagan)" tugmasi bilan uni yopishi mumkin.
3. Ish paytida:
   * **Naqd / Karta** tugmalari sotuvni bir bosishda yakunlaydi. Aralash yoki nasiya bo'lsa, summalarni klaviaturada kiritib "CHEK CHIQARISH" bosiladi.
   * **Kutayotgan cheklar** (9 tagacha): "+" tugmasi joriy chekni kutishga qo'yadi. Cheklar dastur o'chib qolsa ham saqlanadi.
   * **Chek kerak emas** belgisi faqat shu sotuv uchun chekni chop etmaydi (sotuv baribir hisobda).
   * **Kassa pul** (chap menyu): kassadan pul chiqarish (inkassatsiya, mayda pul, xarajat), pul qo'yish, boshqa kassirga pul uzatish (qabul qiluvchi o'z PINi bilan tasdiqlaydi).
   * Skaner: qidiruv maydonini bosish shart emas, kod o'qilishi bilan tovar qo'shiladi.
4. **Z-Hisobot** smenani yopadi: tortmadagi naqd sanab kiritiladi, farq hisobotda ko'rinadi, kassir tizimdan chiqadi. Kutayotgan chek qolgan bo'lsa smena yopilmaydi.
5. Yopilgan smena **egasiga topshiriladi** (pul va qog'oz hisobot), egasi "Qabul qildim" deydi.

## Egasi hisobotni qanday ko'radi
* **Kompyuterda**: Ombor → **Smenalar** (shu kassaning smenalari), **Bosh sahifa** (kunlik kirim/chiqim/vozvrat jurnali).
* **Telefonda**: **Smenalar** tabi (hamma kassalar, serverdan). Tepada "topshirilmagan", "unutilgan", "katta farq" bannerlari. Smena ochiladi, "Qabul qildim" shu yerdan ham bosiladi.
* Qabul qilingan smena o'zgarmaydi. Qaysi qurilmada qabul qilinsa, boshqalarga ham yetib boradi.

## Qoidalar
* Smenasiz savdo yo'q. Eski (egasiz) smena dastur yangilanganda jimgina yopiladi.
* Bir kassir bir vaqtda bitta kassada bitta smena ocha oladi.
* Boshqa kassir yopgan smena **sanalmagan** deb belgilanadi, kim yopgani yoziladi, farq 0 qo'yiladi: egasi tekshiradi.
* Vozvrat uchun egasining PINi kerak; naqd vozvrat qilgan kassirning tortmasidan chiqadi.
* Omborchi tannarx, foyda, Analitika, Hisobotlar, Smenalar va Xodimlarni ko'rmaydi.
* PINni 5 marta noto'g'ri terish ekranni qisqa muddat qulflaydi.

## Printer
Bitta Xprinter ikki ish bajaradi: chek (80 mm qog'oz) va teg (etiket qog'ozi). **Ombor → Teglar** dan teg chop etishdan oldin qog'ozni almashtiring, keyin chek qog'oziga qaytaring.

## Texnik eslatmalar
* Yangi sync hodisalari: `staff_upsert`, `shift_open`, `shift_close` (kengaytirilgan), `cash_op`, `handover_accept`. Server migratsiyasi: `backend/internal/db/migrations/013_cashier_shifts.sql`. Eski server yangi hodisalarni rad etadi: serverni avval yangilang, keyin kassani.
* Mobil API: `GET /api/v1/shifts`, `/shifts/summary`, `/shifts/{id}`, `POST /shifts/{id}/accept` (egasi tokeni).
* **Tezkor tovarlar**: Ombor → Tezkor tovarlar da bo'lim (Sut, Non, Kokatlar...) yaratiladi, tovarlar qidirib qo'shiladi, ↑↓ bilan tartiblanadi. Kassada pastdagi "TEZKOR TOVARLAR" paneli ochiladi: bo'lim, so'ng tovar. Bo'lim yo'q bo'lsa eski yagona qator ko'rinadi. Bo'limlar har kassada alohida saqlanadi.
* Hali qilinmagan: Telegram (serverda yo'q), AI yordamchi (backend tayyorlanmoqda, yangi API kalit kerak), to'liq yangi kassa maketi (chap "Cheklar" ustuni, kalkulyator panel). Maketlar: Claude artifact "Kassir ekrani maketi".
