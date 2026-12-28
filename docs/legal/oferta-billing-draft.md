> **QORALAMA - YURIST KO'RIGIDAN O'TMAGAN.** Bu hujjat "Foydalanish shartlari va ommaviy oferta"
> (`shartlar-draft.md`) ning pullik obuna bo'limi uchun loyiha. Hali yurist tekshirmagan va e'lon qilishga tayyor emas.
> `[YURIST TEKSHIRSIN: ...]` belgilari qonuniy taxminlarni ko'rsatadi. `{{...}}` joylari to'ldirilishi shart.
> Narxlar **taxminiy** (DRAFT): egasi hali tasdiqlamagan. Asos: `docs/research/vendor-admin-billing.md`,
> `docs/research/business-analysis.md`, `uz-legal-research-2026-12.md`. Texnik tavsif: `backend/internal/billing`.

# Pullik obuna, to'lov va xizmatni cheklash tartibi (oferta ilovasi)

Versiya: {{VERSIYA}} · Kuchga kirgan sana: {{SANA}}
Operator: **{{OPERATOR_NAME}}**, STIR (INN): {{INN}}, huquqiy shakli: {{HUQUQIY_SHAKL}}, manzil: {{ADDRESS}},
telefon: {{TELEFON}}, e-pochta: {{EMAIL}}, bank rekvizitlari: {{BANK_REKVIZITLARI}}.
[YURIST TEKSHIRSIN: pul qabul qilishdan oldin Operator YaTT yoki MChJ sifatida ro'yxatdan o'tgan bo'lishi shart;
"Elektron tijorat to'g'risida"gi Qonun 16-modda (oferta tarkibi) va 23-modda (alohida bank hisobi, B2B uchun
e-hisob-faktura va onlayn virtual kassa).]

## 1. Atamalar

1.1. **Kassa dasturi** - do'kondagi kompyuterda (monoblokda) ishlaydigan savdo dasturi. U internetsiz ham ishlaydi.
1.2. **Bulut xizmatlari** - serverimiz orqali ishlaydigan imkoniyatlar: veb-kabinetda tahrirlash, telefon ilovasi
orqali tahrirlash va sinxronlash, sun'iy intellekt (chekdan kirim, yordamchi), bulutdagi hisobotlar va
Telegram xabarlari.
1.3. **Tarif** - xizmat to'plami va uning narxi. **Davr** - to'langan muddat (1 oy yoki 12 oy).
1.4. **Hisob-faktura** - bir davr uchun to'lov hujjati, raqami `BB-<yil>-<tartib raqam>` ko'rinishida
(masalan, `BB-2027-000123`).
1.5. **Imtiyozli muddat (grace)** - davr tugaganidan keyin bulut xizmatlari to'lovsiz ishlab turadigan
{{GRACE_KUNLARI, standart 14}} kun.

## 2. Tariflar va narxlar (taxminiy)

| Tarif | Oylik narx | Yillik narx | Asosiy tarkibi |
|---|---|---|---|
| Bepul | 0 | 0 | 1 kassa, internetsiz savdo |
| Do'kon | {{149 000}} so'm | {{1 490 000}} so'm | bulut, telefon ilovasi, hisobotlar |
| Biznes | {{249 000}} so'm | {{2 490 000}} so'm | Do'kon + kengaytirilgan imkoniyatlar |
| Tarmoq | {{199 000}} so'm / do'kon | {{1 990 000}} so'm / do'kon | 2-10 do'kon |

2.1. Yillik to'lovda 12 oy xizmat 10 oy narxida beriladi ("2 oy bepul").
2.2. Narxlar so'mda. [YURIST TEKSHIRSIN: QQS va aylanma solig'i narxga kiradimi; Operatorning soliq rejimi.]
2.3. Narx o'zgarsa, kamida {{OGOHLANTIRISH_KUNLARI}} kun oldin saytda va kabinetda e'lon qilinadi. To'langan davr
narxi o'zgarmaydi.

## 3. To'lov tartibi (oldindan to'lov)

3.1. Xizmat **oldindan to'lanadi**. Siz kabinetda tarif va davrni tanlaysiz, tizim hisob-faktura ochadi.
3.2. To'lov usullari: Payme, Click (to'lov havolasi orqali) yoki bank o'tkazmasi / naqd (Operator qo'lda
tasdiqlaydi). Karta ma'lumotlaringiz bizning serverimizga kelmaydi: ularni to'lov tashkiloti qayta ishlaydi.
3.3. **Avtomatik yechish yo'q.** Hozir kartangizdan pul o'z-o'zidan yechilmaydi; har bir davr uchun siz o'zingiz
to'laysiz. Kelajakda avtomatik uzaytirish faqat sizning alohida roziligingiz bilan, bir tugma bilan bekor qilish
imkoniyati bilan yoqiladi. [YURIST TEKSHIRSIN: saqlangan karta va takroriy yechish qoidalari, Markaziy bank va
Humo / Uzcard talablari.]
3.4. To'lov kelgan zahoti davr uzaytiriladi:
  - joriy davr hali tugamagan bo'lsa, yangi davr uning oxiridan boshlanadi (oldinroq to'lasangiz hech narsa yo'qolmaydi);
  - imtiyozli muddat ichida to'lasangiz, yangi davr eski davr tugagan kundan boshlanadi;
  - xizmat cheklangan (to'xtatilgan) bo'lsa, yangi davr to'lov kunidan boshlanadi (cheklangan kunlar uchun haq olinmaydi).
3.5. Bir hisob-faktura faqat bir marta to'lanadi. Xato bilan ikki marta to'langan summa {{QAYTARISH_MUDDATI}} ish kuni
ichida qaytariladi yoki keyingi davrga o'tkaziladi (sizning tanlovingiz bo'yicha).
3.6. Yuridik shaxslarga elektron hisob-faktura {{EFAKTURA_OPERATORI}} orqali beriladi.
[YURIST TEKSHIRSIN: B2B uchun e-hisob-faktura va virtual kassa majburiyati.]

## 4. To'lov kechiksa: xizmatni cheklash siyosati

**Asosiy qoida: to'lov kechiksa ham kassa dasturi savdoni TO'XTATMAYDI.**

4.1. **Davr tugadi, to'lov yo'q ("muddati o'tgan")**: {{GRACE_KUNLARI, standart 14}} kunlik imtiyozli muddat
boshlanadi. Bu vaqtda hamma narsa avvalgidek ishlaydi; kabinetda va kassada eslatma ko'rinadi.
4.2. **Imtiyozli muddat ham tugadi ("cheklangan")**: faqat bulut xizmatlari cheklanadi:
  - veb-kabinet va telefon ilovasi orqali tovar va narxlarni tahrirlash;
  - sun'iy intellekt (chekdan kirim, yordamchi);
  - bulutdagi kengaytirilgan hisobotlar.
  Bunday so'rovlarga tizim "obuna kerak" deb javob beradi.
4.3. **Cheklangan holatda ham doimo ishlaydi**:
  - kassada sotish, qaytarish, smena ochish va yopish, X va Z hisobotlar, chek chop etish;
  - kassadagi har bir sotuvning serverga yuborilishi (sinxron). **Sotuvlar hech qachon yo'qolmaydi va rad etilmaydi**;
  - ma'lumotlaringizni ko'rish va eksport qilish huquqi.
4.4. To'lov kelishi bilan barcha bulut xizmatlari darhol (bir necha daqiqa ichida) qayta yoqiladi.
4.5. Biz cheklash sababli ma'lumotlaringizni o'chirmaymiz. Obuna bekor qilingandan keyin ma'lumotlar
{{SAQLASH_MUDDATI}} davomida saqlanadi, so'ng sizga oldindan xabar berib o'chiriladi.
[YURIST TEKSHIRSIN: shaxsiy ma'lumotlarni saqlash muddati, "Shaxsga doir ma'lumotlar to'g'risida"gi Qonun.]
4.6. Litsenziya: kassa dasturining litsenziyasi to'langan davr oxiri + imtiyozli muddatgacha uzaytiriladi.
[TEXNIK ESLATMA: kassa dasturi "muddati tugagan" (sinov yoki to'langan davr) holatda ham sotish, qaytarish,
smena va X/Z hisobotlarni davom ettiradi, sotuvlarni serverga yuboradi va faqat bulut xizmatlarini (AI yordamchi,
yangi telefon ulash) cheklaydi; kassada "Obuna muddati tugagan: bulut xizmatlari cheklangan. Savdo davom etadi."
degan bloklamaydigan eslatma turadi. Server ham muddati tugagan tokenli kassaning sinxronini rad etmaydi. Savdoni
faqat qaroqchilikka qarshi holatlar to'xtatadi: hech qachon serverda ro'yxatdan o'tmagan o'rnatish, soxta yoki boshqa
kompyuterdan ko'chirilgan litsenziya, orqaga surilgan soat. Operator litsenziyani bekor qilsa (masalan, firibgarlik),
server sinxronni rad etadi, sotuvlar esa kassada navbatda saqlanib turadi. Bu matn
e'lon qilinishidan oldin shu o'zgarishli kassa versiyasi barcha do'konlarga chiqarilgan bo'lishi shart.]

## 5. Sinov muddati

5.1. Yangi do'kon uchun {{SINOV_KUNLARI, 14}} kunlik bepul sinov; karta talab qilinmaydi.
5.2. Sinov tugab to'lov qilinmasa, 4-bo'limdagi tartib qo'llanadi: kassa sotishda davom etadi, bulut xizmatlari
imtiyozli muddatdan keyin cheklanadi.
5.3. Operator sinov muddatini o'z qarori bilan uzaytirishi mumkin (har bir o'zgarish tizimda qayd etiladi).

## 6. Tarifni almashtirish va bekor qilish

6.1. Tarifni almashtirish keyingi hisob-fakturadan kuchga kiradi; joriy davr uchun qo'shimcha to'lov yoki qayta
hisob-kitob (proratsiya) qilinmaydi.
6.2. Obunani istalgan vaqtda bekor qilishingiz mumkin: to'langan davr oxirigacha xizmat ishlaydi, keyin
bulut xizmatlari cheklanadi, kassa sotishda davom etadi.
6.3. Ishlatilmagan to'liq oylar uchun pul qaytarish: {{QAYTARISH_TARTIBI}}.
[YURIST TEKSHIRSIN: "Elektron tijorat to'g'risida"gi Qonun 16-modda (qaytarish tartibi ofertada ko'rsatilishi shart),
"Iste'molchilarning huquqlarini himoya qilish to'g'risida"gi Qonun B2B obunaga qo'llanadimi.]

## 7. Hisob va dalillar

7.1. Har bir hisob-faktura, to'lov, holat o'zgarishi (muddati o'tdi, cheklandi, qayta yoqildi) va Operator
xodimining qo'lda qilgan har bir harakati o'zgartirib bo'lmaydigan jurnalda saqlanadi.
7.2. To'lov bo'yicha nizo bo'lsa, to'lov tashkilotining tranzaksiya raqami va jurnal yozuvlari dalil sifatida
ishlatiladi. Murojaat: {{TELEFON}}, {{EMAIL}}, javob muddati {{JAVOB_MUDDATI}} ish kuni.

## 8. Yakuniy qoidalar

8.1. Bu ilova `shartlar-draft.md` (Foydalanish shartlari va ommaviy oferta) ning ajralmas qismi.
8.2. Qarama-qarshilik bo'lsa, pullik obuna masalalarida shu ilova ustun.
8.3. Matn davlat tilida; boshqa tillardagi tarjimalar faqat qulaylik uchun.
[YURIST TEKSHIRSIN: Qonun 21-modda.]
