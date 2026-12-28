# Bari Biz!: biznes tahlili (bozor, narx, savdo kanallari, unit-iqtisodiyot) (2026-12-28)

Bu hujjat investitsiya yoki huquqiy maslahat emas. Bu ichki rejalashtirish uchun yozilgan qoralama. Raqamlar ochiq manbalardan va aniq yozilgan farazlardan olingan.

**Belgilar** (oldingi tadqiqotlar bilan bir xil, ikkitasi qo'shildi):
- **[T]**: sahifa yoki PDF o'qildi, raqam shu yerdan olindi.
- **[Y]**: yangilik, e'lon (OLX), qidiruv natijasi parchasi yoki ikkinchi darajali manba. Mustaqil tasdiq yo'q.
- **[N]**: topilmadi yoki tasdiqlanmadi.
- **[F]**: **faraz**. Bu bizning taxminimiz, manba yo'q. Sinovdan keyin almashtirilishi kerak.
- **[H]**: manbadagi raqamlardan **hisoblangan** qiymat (formula yonida yozilgan).

Valyuta kursi: **1 USD ≈ 12 500 so'm [H]**. 2025 yilda terminal to'lovlari 460,25 trln so'm = $36,8 mlrd deb berilgan (https://daryo.uz/en/2026/02/09/bank-cards-exceed-68mn-in-uzbekistan-amid-rapid-expansion-of-digital-payments/), 460,25 / 36,8 ≈ 12 507. Halyk Finance'ning 482 trln so'm ≈ $38 mlrd baholashi ham shunga yaqin.

**Bog'liq hujjatlar (takrorlanmaydi):** `pos-uzbekistan.md` (raqobatchilar jadvali, fiskal, UzQR, Asl Belgisi, 15 ta funksiya yaxshilanishi), `pos-global.md` (jahon POS'lari), `pos-opensource.md` (ochiq kod, litsenziyalar), `docs/legal/shartlar-draft.md` (tarif va to'lov bandlari hali bo'sh), `web/src/i18n/uz.ts` (saytda hozir "Bepul / Biznes / AI" tariflari bor, narx yo'q, "asosiy POS bepul" deb yozilgan).

---

## 0. Qisqa xulosa

1. **Bozor katta, lekin parchalangan va hali qo'lda ishlaydi.** Chakana savdoda ~85 ming tijorat korxonasi [Y] va ~118 ming chakana savdo bilan shug'ullanadigan YaTT bor (2024 boshi) [Y]. Savdoning 87% i an'anaviy kanallarda (kichik do'kon, bozor, kiosk) [T]. Bozorlar ulushi 2016 yildagi 69% dan 2025 yilda 48% ga tushgan, do'konlar ulushi esa 47% ga chiqqan [T]. Formallashuv (onlayn-KKM, naqdsiz to'lov, markirovka) bizni o'stiradigan asosiy omil.
2. **Narx koridori aniq.** Billz 99 000 – 999 000 so'm/oy [T]. Mahalliy kichik POS'lar e'lonlarda 149 000 – 199 000 so'm/oy so'raydi [Y]. Poster $26–62/oy [T], MoySklad 1 400–9 800 rubl/oy [T]. Kichik oziq-ovqat do'koni uchun "shirin nuqta" taxminan **120 000 – 200 000 so'm/oy** [F].
3. **Tavsiya etilgan paketlar:** *Bepul* (1 kassa, offline POS; saytdagi va'da saqlanadi) → *Do'kon* 149 000 so'm/oy → *Biznes* 249 000 so'm/oy → *Tarmoq* 199 000 so'm/oy har bir do'kon uchun (2–10 do'kon). Yillik to'lovda 2 oy bepul. Uskuna to'plami (monoblok + printer + skaner + tortma) ~5,2 mln so'm, o'rnatish bilan [F].
4. **Unit-iqtisodiyot (farazlar bilan):** ARPU ~200 000 so'm/oy, yalpi marja ~80%, CAC ~500 000 so'm, oylik churn 4% → LTV ~4,0 mln so'm, LTV/CAC ~8, CAC qoplanishi ~3 oy [F/H]. Eng katta noaniqlik: churn va qo'llab-quvvatlash xarajati.
5. **Eng katta xavf:** hozir haqiqiy fiskal integratsiya yo'q (`pos-uzbekistan.md` 0-bo'lim). Fiskalga majbur do'konga biz faqat "ombor + nazorat + egasi uchun telefon" sifatida, uning mavjud kassasi yonida sotila olamiz. Reyestrdagi virtual kassa bilan hamkorlik 12 oylik rejaning 1-chorak ustuvorligi.
6. **Kanallar:** birinchi 100 do'kon o'zimiz (bitta tuman, bitta bozor atrofida), keyin dilerlar (uskuna sotuvchilar). Ichimlik distribyutorlari va to'lov tashkilotlari (Payme/Click/Uzum) bilan hamkorlik 2–4 choraklar uchun.

---

## 1. Bozor hajmi va tuzilishi

### 1.1 O'zbekiston: asosiy raqamlar

| Ko'rsatkich | Qiymat | Sana | Belgi | Manba |
|---|---|---|---|---|
| Chakana savdo aylanmasi | 482 443,1 mlrd so'm (~$38 mlrd) | 2025 | [Y]/[T] | stat.uz reliz (qidiruv parchasi); Halyk Finance PDF [T] |
| Chakana savdo real o'sishi | +11,2% (2025), +22,9% (2026 yan–apr) | 2025–2026 | [T] | Halyk Finance |
| Kichik biznes ulushi aylanmada | ~83% | 2025 | [T] | Halyk Finance; stat.uz |
| Bozorlar ulushi aylanmada | 69% (2016) → 48% (2025); do'konlar 47%, e-tijorat ~5% | 2025 | [T] | Halyk Finance |
| Toshkent shahri ulushi | 27% aylanma; 5 ta yirik hudud 61%; 8 ta hudud ~80% | 2025 | [T] | Halyk Finance |
| Savdo sohasidagi korxonalar (ulgurji + chakana) | 153 370 | 2025-01-01 | [T] | stat.uz 66247 |
| Chakana savdo tijorat korxonalari | 84 838 (ulgurji 50 086) | 2025-10-01 | [Y] | stat.uz reliz (qidiruv parchasi) |
| Chakana savdodagi kichik va mikrofirmalar | 86 726 | 2026 yanvar reliz | [Y] | stat.uz |
| Faol YaTT (jami) | 357 883 | 2026-10-01 | [T] | stat.uz 70950 |
| Chakana savdo bilan shug'ullanadigan YaTT | 118 112 | 2024-01-01 | [Y] | gov.uz/soliq infografika 14304 (qidiruv parchasi) |
| Joylashtirish va ovqatlanish korxonalari | 30 374 | 2025-01-01 | [T] | stat.uz 66247 |
| An'anaviy savdo ulushi (FMCG) | 87% (Qozog'istonda 45%) | 2026 | [T] | NIQ BevAl Uzbekistan snapshot |
| NIQ 6 ta shahardagi do'konlar xaritasi | 14 803 do'kon (727 tasi alkogol do'koni) | 2026 | [T] | NIQ |
| Savdoda bandlar | >1,5 mln kishi (bandlarning 10,1%) | 2025 | [T] | Halyk Finance |
| O'rtacha ish haqi | ~6 mln so'm/oy | 2025 H1 | [T] | NIQ |
| Oziq-ovqatning uy xo'jaligi xarajatidagi ulushi | 56,5% | 2025 | [T] | Halyk Finance |

Ehtiyot: YaTT soni bo'yicha stat.uz relizlari bir-biriga zid (2026-04-01 da 324 090, 2026-07-01 da 375 071, 2026-10-01 da 357 883) [Y/T]. Metodika o'zgargan bo'lishi mumkin. Korxona soni "do'kon soni" degani emas: bitta korxonada bir nechta nuqta bo'lishi mumkin, ba'zi YaTT esa bozordagi rastada ishlaydi.

### 1.2 POS va onlayn-KKM bilan qamrov

- **Onlayn-KKM soni bo'yicha yangi rasmiy raqam topilmadi [N].** Oxirgi topilgani: 2021 yil iyun oxirida 140 ming korxona 165 mingdan ortiq qurilma ro'yxatdan o'tkazgan [Y: spot.uz 2021]. 2020 yilda Soliq qo'mitasi o'rnatilgan onlayn kassalarning 40% dan ko'pi ishlatilmayotganini aytgan [Y: kun.uz 2020].
- **Payme Business** 73 000 dan ortiq kompaniya foydalanadi (2024) [Y: spot.uz 2024-02-27].
- **Billz** 4 000+ biznes deydi [Y, `pos-uzbekistan.md`].
- **iiko** O'zbekistonda ~1 000 restoran (2023) [Y].
- Bank kartalari 68,27 mln dona (2026-01-01). Terminal to'lovlari 2025 yilda 460,25 trln so'm, 2024 yilda 326,7 trln so'm [Y: daryo.uz].
- Karta tranzaksiyalarida naqdsiz ulush 68% (2021) → 81% (2025). Karta orqali naqdsiz to'lovlar YaIMning ~72% i [T: KPMG]. Barcha to'lovlarda naqdsiz ulush ~43% (Mastercard rahbari) yoki ~40% (2024, Euronews) [Y].
- **Xulosa [F]:** "dasturiy POS + ombor hisobi" bilan ishlaydigan kichik oziq-ovqat do'konlari ulushi past. Fiskal talab tufayli ko'p do'konda faqat onlayn-KKM yoki virtual kassa bor, ombor va nasiya esa daftarda yuritiladi. Bu taxminni dala intervyulari bilan tekshirish kerak (7-bo'lim, 1-chorak KPI).

### 1.3 Hajm hisobi (TAM / SAM / SOM)

| Qatlam | Ta'rif | Hajm | Belgi |
|---|---|---|---|
| TAM (nuqtalar) | Chakana tijorat korxonalari + chakana YaTT + ovqatlanish korxonalari | 84 838 + 118 112 + 30 374 ≈ **233 ming** subyekt | [H] (har xil sanalar, ustma-ust tushish bo'lishi mumkin) |
| TAM (pul) | 233 ming × 200 000 so'm × 12 | ≈ **559 mlrd so'm/yil (~$45 mln)** | [H] + ARPU [F] |
| SAM | Doimiy joyi bor oziq-ovqat/ichimlik do'konlari va kichik kafelar: TAM ning ~35–45% i | ≈ **80–105 ming** nuqta → 190–250 mlrd so'm/yil | [F] |
| SOM (12 oy) | Bitta viloyat + Toshkent, to'g'ridan-to'g'ri savdo va 3–5 diler | **400 ta pullik do'kon** (≈ 80–100 mln so'm MRR) | [F] (7-bo'lim) |
| SOM (36 oy) | SAM ning ~4–5% i | **3 000 – 5 000** pullik do'kon | [F] |

Taqqoslash uchun: Billz 4 000+ biznesga yetgan [Y]. Bu 3 yillik SOM real ekanini ko'rsatadi, lekin Billz bu yo'lni ko'p yillar va katta jamoa bilan o'tgan [F].

### 1.4 O'sish omillari (2026–2027)

`pos-uzbekistan.md` 2-bo'limda tafsilot bor. Bu yerda faqat biznesga ta'siri:

| Omil | Holat | Bizga ta'siri |
|---|---|---|
| Onlayn-KKM / virtual kassa majburiyati | Reyestrdagi vositalar majburiy; jarima 20 mln so'm; reyestr tozalanmoqda (E-POS, Uzkass-185 chiqarildi) [Y] | Do'kon "kassa" sotib olishga majbur. Biz **fiskal hamkor** bilan bo'lmasak, shu xarid qarorida yo'qmiz |
| Formallashuv va soliq cashback | 2025 yilda 15 trln so'm+ cashback [Y: kun.uz]; formallashuv rasmiy aylanmani oshirmoqda [T: Halyk] | Chek beradigan do'konga xaridor ko'proq keladi. Hisobni to'g'ri yuritish kerak bo'ladi |
| Asl Belgisi | Suv, salqin ichimliklar, pivo, tamaki guruhlari platformada [Y: buxgalter.uz]; ichimliklar agregatsiyasi 2027-04-01 ga ko'chirilgan; UzBev ichimliklarni chiqarishni so'ramoqda [T: kun.uz]; o'simlik yog'i 2027-07-01 dan [Y] | Bizning ichimlik yo'nalishi (DataMatrix, blok/dona) aynan shu og'riqqa javob. Lekin qoida o'zgaruvchan |
| UzQR | 2026-07-01 dan majburiy, savdogar komissiyasi 0,65% [Y] | Kassada QR to'lov turi, Z-hisobotda alohida. To'lov tashkilotlari bilan hamkorlik uchun sabab |
| Naqdsiz to'lov o'sishi | Yuqoriga qarang | Karta/QR bo'yicha kassa solishtirish qiymati oshadi |
| Modern trade o'sishi | Hozir 13% [T] | Uzoq muddatda kichik do'konlar tarmoqqa birlashadi yoki yo'qoladi; "mini-tarmoq" segmentini erta egallash kerak |

### 1.5 Markaziy Osiyo (qisqa)

| Mamlakat | Topilgan raqam | Belgi | Izoh |
|---|---|---|---|
| Qozog'iston | ~1,18 mln KKM ishlatilmoqda; reyestrda 174 model; 2025 yilda 100 dan ortiq onlayn bo'lmagan model chiqarilgan [Y: zakon.kz, gov.kz/kgd]. Modern trade 55% [T: NIQ]. Webkassa (onlayn kassa) dilerlarda ~30–45 ming tenge/yil [Y: 1cbit.kz, satu.kz] | [Y]/[T] | Bozor katta, lekin to'yingan: arzon fiskal kassa va kuchli mahalliy ekotizimlar. Rus tili va boshqa fiskal protokol kerak |
| Qirg'iziston | 131 283 KKM (2025, 2024 yilda 117 776) [Y: kaktus.media]; chakana savdoda KKM majburiy; reyestrda 33 model, 25 ta TXM [Y: 24.kg] | [Y] | Kichikroq bozor, o'zbek tiliga yaqin hudud (O'sh, Jalolobod). 2–3 yildan keyingi birinchi eksport nomzodi |
| Tojikiston | Fiskal talablar bo'yicha ma'lumot topilmadi | [N] | Alohida tadqiqot kerak |

Tavsiya [F]: 18–24 oy ichida O'zbekistondan chiqmaslik. Har bir mamlakatda fiskal adapter, til va to'lov integratsiyasi alohida loyiha. Arxitekturada `FiscalProvider` adapteri bor, shuning uchun texnik yo'l ochiq.

---

## 2. Mijoz segmentlari va "bajarilishi kerak bo'lgan ishlar" (JTBD)

| Segment | Profil [F] | Asosiy ishlar (JTBD) | Qaror qabul qiluvchi | To'lashga tayyorlik [F] | Bizning mosligimiz |
|---|---|---|---|---|---|
| **A. Mikro do'kon** (mahalla do'koni, 1 kassa, 300–1 500 SKU, egasi o'zi sotadi) | YaTT, ko'pincha qaylig'i yoki o'g'li kassada | "Nasiyani yo'qotmay yozish", "kunlik tushumni bilish", "nima tugaganini bilish" | Egasi (ko'pincha erkak, 35–55 yosh), tavsiya: qo'shni do'kon, distribyutor agenti | 0 – 100 000 so'm/oy. Bepul yoki uskuna bilan birga | Bepul tarif + nasiya + Telegram hisobot. Ko'p qismi bepulda qoladi |
| **B. Ichimlik/oziq-ovqat do'koni** (1–2 kassa, 1 500–5 000 SKU, 1–3 xodim) | YaTT yoki MChJ, ombor/kirim muntazam | "Kassir o'g'irlamasin", "blok/dona va tannarxni to'g'ri hisoblash", "ta'minotchiga qarzni bilish", "markirovkali ichimlikni to'g'ri sotish" | Egasi; texnik savolda o'g'li yoki tanish "kompyuterchi" | **120 000 – 200 000 so'm/oy** | **Asosiy maqsad segment.** Kassir/ombor rollari, kassir tannarxni ko'rmaydi, Z-hisobot, Telegram bot, mobil ilova |
| **C. Mini-tarmoq** (2–10 do'kon) | MChJ, hisobchi bor, ba'zan 1C | "Hamma do'konni telefondan ko'rish", "do'konlar orasida tovar ko'chirish", "markaziy narx" | Egasi + hisobchi; ba'zan 1C dileri | 200 000 – 300 000 so'm/oy har bir do'kon | Qisman: server tenant bor, filial/transfer yo'q (`pos-global.md` #12). 2-yarim yil uchun |
| **D. Kafe / fast-food** | 1–3 kassa, oshxona, yetkazib berish | "Buyurtmani oshxonaga tez yetkazish", "retsept bo'yicha xom ashyo hisobi", "Uzum Tezkor/Yandex buyurtmalari" | Egasi yoki menejer | 150 000 – 400 000 so'm/oy (Poster $26–62 bilan raqobat [T]) | `v2-cafe` tarmog'ida (alohida). iiko va Poster kuchli. 1-yilda asosiy fokus emas |

**Xarid qarori qanday bo'ladi [F, intervyu bilan tekshirilsin]:**
- Ishonch omillari: tanish tavsiyasi, jonli namoyish do'konning o'z tovarida, "internet yo'q bo'lsa ham ishlaydi" ko'rsatilishi, o'rnatish va o'qitishni kim qilishi.
- To'siqlar: oylik to'lovdan qo'rqish ("dastur uchun nima uchun har oy to'layman?"), eski ma'lumotni ko'chirish, fiskal kassa bilan moslik, kassirni o'qitish.
- To'lov odati: naqd yoki Payme/Click orqali, ko'pincha oylab. Yillik oldindan to'lov faqat chegirma va ishonch bo'lsa.

---

## 3. Raqobatchilar: narx va paketlar

`pos-uzbekistan.md` 1-bo'limdagi jadvalni to'ldiradi. Bu yerda faqat narx modeli.

| Mahsulot | Narx | Narx birligi | Bepul davr / chegirma | O'rnatish / uskuna | Belgi | Manba |
|---|---|---|---|---|---|---|
| **Billz** | Lite 99 000; Start 299 000; Advanced 499 000; Pro 999 000 so'm/oy | Hisob bo'yicha; foydalanuvchi va mijoz limitlari (Lite: 3 foydalanuvchi, 50 tovar); qo'shimcha do'kon +179 000 so'm/oy (Start: 3 tagacha, Advanced: 5 tagacha); 10+ do'kon individual | 7 kun bepul; yillik to'lovda 20% chegirma | Tovar kiritish, uskuna ulash va o'qitish "bepul" deb ko'rsatilgan; uskuna narxi yo'q | [T] | https://billz.io/prices |
| **Poster** | Mini $26 ($29); Business $44 ($49); Pro $62 ($69)/oy | Joy (zaved) bo'yicha; qo'shimcha kassa $19; ofitsiant ilovasi $9/oy | 15 kun (Pro); yillik to'lovda ~10% arzon (pastki narx yillik deb taxmin) | Fiskal: Multikassa $28 bir martalik + $8/oy + $5/oy integratsiya [T, `pos-uzbekistan.md`] | [T] | https://joinposter.com/en/pricing |
| **MoySklad** (RF) | Bepul (5 xodim, 2 savdo nuqtasi, 100 tovar); Start 495; Bazaviy 1 400; Prof 4 100; Korp 9 800 rubl/oy | Tarif + qo'shimcha savdo nuqtasi 700 rubl/oy | Yillik to'lovda 25% (aksiya) | Multikassa bilan O'zbekiston integratsiyasi bor [Y: spot.uz 2024] | [T] | https://www.moysklad.ru/subscription-2026/ |
| **iiko** | Ochiq narx yo'q | Dilerlar orqali, loyiha bo'yicha | – | "Kalit topshirish" o'rnatish, o'qitish (OLX diler e'lonlari) | [N]/[Y] | olx.uz iiko e'lonlari |
| **1C (Roznitsa va boshqalar)** | O'zbekiston uchun so'mdagi narx topilmadi; RF'da bulutli 1C Roznitsa 1 600 rubl/oy dan | Litsenziya + diler xizmati | – | Diler orqali sozlash | [N]/[Y] | infostart.ru, astral.ru (RF) |
| **Smartup** | Ochiq narx topilmadi | Asosan distribyutsiya/SFA | – | – | [N] | – |
| **Smart Business P10 (CDTI, UZCARD bilan)** | Terminal 990 000 so'm; ulanishda bir martalik 1,69 mln so'm (3 oylik "Start" tarifi + onlayn-KKM sozlash) | Qurilma + tarif | Reklama aksiyasi, 3 000 dona | Terminal = kassa + POS-terminal | [Y] | https://www.spot.uz/ru/2026/02/12/cdti/ |
| **Multikassa** (virtual kassa) | Poster orqali $8/oy + $28 ulanish; o'z narxi ochiq emas | Kassa bo'yicha | – | – | [T]/[N] | joinposter.com, spot.uz 2024 |
| **REGOS** (mahalliy) | Narx e'londa yo'q ("byudjetga qarab") | – | – | "Kalit topshirish" ulash va o'qitish | [Y] | olx.uz (2026-12-07 e'lon) |
| **Mahalliy kichik POS'lar** (OLX) | 149 000 so'm/oy; boshqasida 499 000 so'm sozlash + 199 000 so'm/oy | Do'kon/kassa | Octopos "1 oy bepul" | – | [Y] (e'lon sahifalari o'chirilgan, faqat qidiruv parchasi) | olx.uz qidiruv natijalari |
| **Qozog'iston: Webkassa** | ~17–20 ming tenge / 6 oy; ~30–45 ming tenge / yil | Kassa bo'yicha | – | O'rnatish va ro'yxatdan o'tkazish ~47 792 tenge | [Y] | 1cbit.kz, satu.kz |

**Uskuna narxlari (to'plam uchun asos):**

| Uskuna | Narx | Belgi | Manba |
|---|---|---|---|
| POS monoblok (kassa uchun) | 2 800 000 so'm; "to'liq avtomatlashtirish 6 000 000 so'm va undan yuqori" (2026-12-14 e'lon) | [Y] | https://www.olx.uz/d/obyavlenie/kassa-aparat-monoblok-xprinet-orbit-skaner-jowi-iiko-clopos-linko-ID4jmIm.html |
| Ishlatilgan sensorli monoblok (i5, 8/128) | 340 USD | [Y] | olx.uz qidiruv parchasi |
| Xprinter chek printeri (58/80 mm) | ~290 000 – 580 000 so'm (XP-58IIH 288 458; XP-80T 464 550; XP-N160II 580 000) | [Y] | uzum.uz, glotr.uz qidiruv parchalari |
| 2D (DataMatrix) skaner | Narx topilmadi | [N] | Faraz: 400 000 – 700 000 so'm [F] |
| Pul tortmasi | Narx topilmadi | [N] | Faraz: 300 000 – 450 000 so'm [F] |
| Bank POS-terminal | HUMO aksiyasi 1,5 mln so'm (2026 mart–aprel); Ipotekabank ijara 49 000 so'm/oy | [Y] | spot.uz 2026-03-17; ipotekabank.uz |

**Kuzatuvlar:**
1. Bozorda ikki model bor: **obuna** (Billz, Poster, MoySklad) va **diler orqali loyiha** (iiko, 1C, REGOS: o'rnatish + litsenziya + xizmat). Kichik do'kon uchun obuna normaga aylangan [F].
2. Hamma obunachilar **bepul sinov** beradi (7–15 kun) va **yillik chegirma** (10–25%) [T].
3. Billz arzon Lite tarifini (99 000) qattiq cheklaydi (50 tovar), shuning uchun real kirish narxi 299 000 so'm/oy [T/H]. Oziq-ovqat do'koni uchun bu qimmat. Bu bizning eng aniq narx bo'shlig'imiz [F].
4. Bank va terminal paketlari (CDTI + UZCARD) "kassa + terminal + tarif"ni bitta to'lovda sotadi [Y]. Bu fiskal ehtiyojni yopadi, lekin ombor, nasiya va egasi uchun hisobotni yopmaydi.

---

## 4. Tavsiya etilgan narx va paketlar

### 4.1 Tamoyillar

1. **Saytdagi va'dani buzmaslik.** Saytda "Hozirgi to'liq POS bepul" deb yozilgan (`web/src/i18n/uz.ts`), shartlarda pullik tariflar haqida kamida N kun oldin ogohlantirish va'da qilingan (`shartlar-draft.md` 3.6). Shuning uchun **1 kassali offline POS bepul qoladi**, pul esa egasiga beriladigan bulut qiymati (telefon, bot, tahlil, zaxira, ko'p qurilma) uchun olinadi. Hozirgi foydalanuvchilarga 6–12 oylik imtiyoz (grandfathering) [F].
2. **Bepul tarif = anti-piratlik va reklama.** Desktop ilova offline ishlaydi, demak uni buzib ishlatish oson. Asosiy kassani bepul qilish "buzilgan nusxa"ga sababni yo'qotadi. Pulli qiymat serverda (sinxron, bot, mobil, AI) bo'lgani uchun uni o'g'irlab bo'lmaydi [F].
3. **Narx birligi: do'kon (filial).** Qurilma va foydalanuvchi limitlari faqat to'siq sifatida. Billz va MoySklad ham shu modelda [T].
4. **So'mda, oylik va yillik.** Yillik = 10 oy narxi (≈17% chegirma), Billz 20% va MoySklad 25% oralig'ida [T/F].

### 4.2 Paketlar

| | **Bepul** | **Do'kon** | **Biznes** | **Tarmoq** |
|---|---|---|---|---|
| Narx (oylik) | 0 | **149 000 so'm** | **249 000 so'm** | **199 000 so'm / do'kon** (kamida 2, 10 tagacha; 10+ individual) |
| Narx (yillik) | 0 | 1 490 000 so'm | 2 490 000 so'm | 1 990 000 so'm / do'kon |
| Kim uchun | Segment A | Segment B (asosiy) | B, katta, 2–3 kassa | C |
| Kassa (desktop) | 1 | 1 | 3 tagacha | Har do'konga 2 ta, qo'shimchasi +49 000 |
| Offline sotuv, shtrix-kod, blok/dona, X/Z | ✔ | ✔ | ✔ | ✔ |
| Ombor, kirim, ta'minotchi qarzi | ✔ | ✔ | ✔ | ✔ |
| Nasiya daftari | ✔ (lokal) | ✔ + eslatma | ✔ + eslatma | ✔ |
| DataMatrix / Asl Belgisi (lokal tekshiruv) | ✔ | ✔ | ✔ | ✔ |
| Egasi uchun telefon ilovasi | Faqat bugungi tushum | ✔ to'liq | ✔ | ✔ + barcha do'konlar |
| Telegram bot | `/bugun` | `/bugun /qoldiq /kam /qarz`, Z-hisobot | ✔ + anomaliya ogohlantirishlari | ✔ |
| Bulutda saqlash / zaxira | 30 kun tarix | Cheksiz tarix, kunlik zaxira | ✔ | ✔ |
| Tahlil (foyda, TOP, o'lik tovar) | – | ✔ | ✔ | ✔ + do'konlar taqqoslashi |
| Rollar (kassir/omborchi PIN) | 1 kassir | 3 xodim | 10 xodim | Cheksiz |
| AI: chekdan kirim | – | – | ✔ (oyiga N ta chek) | ✔ |
| Buyurtma ro'yxati / PO, yorliq chop etish | – | Buyurtma ro'yxati | ✔ PO | ✔ + do'konlar orasida ko'chirish (rejada) |
| Qo'llab-quvvatlash | Telegram guruh | Telegram, 1 ish kunida javob | Telefon, 4 soatda | Shaxsiy menejer |

**Qo'shimchalar (add-on) [F]:**
- **Fiskal (virtual kassa)**: hamkor provayder narxi + 20–30% ustama, yoki provayder bilan daromad bo'lish. Taqqoslash: Multikassa $8/oy [T]. Integratsiya tayyor bo'lmaguncha **sotilmaydi va saytda va'da qilinmaydi**.
- **O'rnatish va ma'lumot ko'chirish**: 300 000 so'm bir martalik (Toshkentda), viloyatda +yo'l haqi. Yillik to'lovda bepul. Taqqoslash: OLX'da 499 000 so'm sozlash [Y]. Billz bepul deydi [T], shuning uchun yuqori bo'lmasin.
- **Qo'shimcha kassa**: 49 000 so'm/oy.
- **Sinov:** Do'kon va Biznes uchun **14 kun bepul**, karta talab qilinmaydi (Billz 7 kun, Poster 15 kun [T]). Sinov tugagach Bepul tarifga avtomatik tushadi, ma'lumot o'chirilmaydi.

### 4.3 Uskuna to'plami ("Kalit topshirish kassa")

| Komponent | Tannarx (faraz) | Asos |
|---|---|---|
| 15" sensorli POS monoblok (Windows 10) | 2 800 000 | OLX e'lon [Y] |
| Xprinter 80 mm chek printeri | 480 000 | uzum.uz [Y] |
| 2D DataMatrix skaner | 550 000 | [F] |
| Pul tortmasi | 350 000 | [F] |
| Yetkazish, o'rnatish, o'qitish (2–3 soat) | 150 000 | [F] |
| **Tannarx jami** | **≈ 4 330 000 so'm (~$346)** | [H] |
| **Sotuv narxi** | **5 200 000 so'm**, ichida 3 oylik "Do'kon" tarifi | [F] |
| Yalpi foyda | ≈ 870 000 so'm (~17%), shundan 5% kafolat zaxirasi | [H] |

- Taqqoslash: OLX'da "to'liq avtomatlashtirish 6 mln so'm dan" [Y]. Bizning narx biroz past va tarifni o'z ichiga oladi.
- **Bo'lib to'lash**: 3/6/12 oy. Hamkor bank yoki muddatli to'lov xizmati (masalan, Uzum Nasiya) orqali, risk bizda qolmasligi kerak [F]. Muddatli to'lov xizmatlari shartlari tekshirilmagan [N].
- Kafolat: 12 oy, almashtirish uchun **zaxira monoblok** (har 50 do'konga 1 ta) [F]. Monoblok buzilganda do'kon to'xtamasligi uchun "eski noutbukka o'rnatish" yo'riqnomasi.
- Printer: xotiradagi qoida (XP-Q371U to'g'ridan-to'g'ri USB + TSPL, har do'kon uchun alohida yoqiladi) to'plam modelini tanlashda hisobga olinsin. To'plamga bitta standart printer modelini tanlash qo'llab-quvvatlashni arzonlashtiradi [F].

### 4.4 Diler / hamkor ulushi

| Hamkor turi | Taklif [F] | Taqqoslash |
|---|---|---|
| **Diler (uskuna sotuvchi, "kompyuterchi")** | Obunaning 30% i birinchi 12 oy, keyin 15% umrbod; uskuna to'plamida 8–10% (yoki o'z uskunasini sotadi); o'rnatish to'lovi to'liq dilerga | Poster dilerga "50% gacha" (reja bajarilsa) [Y: joinposter.com/en/partner qidiruv parchasi]. SaaS affiliate dasturlarida 20–30% doimiy [Y] |
| **Tavsiyachi (mijoz do'kon)** | Har bir to'lagan yangi do'kon uchun 1 oy bepul (ikkala tomonga) | – |
| **Distribyutor agenti** | Har bir faollashgan do'kon uchun bir martalik 100 000 so'm + distribyutorga ma'lumot almashinuvi qiymati (5-bo'lim) | – |
| **Bank / to'lov tashkiloti** | Do'kon uchun 3 oy bepul (hamkor hisobidan) yoki daromad bo'lish 20% | Billz + TBC Bank hamkorligi [Y] |

Qoida: dilerga to'lov faqat mijoz **to'lagandan** keyin, oylik, churn bo'lsa to'xtaydi. Diler 1-darajali qo'llab-quvvatlashni (joyiga borish) o'z zimmasiga oladi.

### 4.5 Unit-iqtisodiyot

Hamma qiymatlar **farazlar**. Maqsad: qaysi o'zgaruvchi muhimligini ko'rsatish.

**Kirish farazlari**

| Parametr | Qiymat | Belgi va asos |
|---|---|---|
| Pullik mijozlar aralashmasi | Do'kon 60%, Biznes 30%, Tarmoq 10% (o'rtacha 3 do'kon) | [F] |
| Ro'yxat bo'yicha ARPU | 0,6×149k + 0,3×249k + 0,1×597k ≈ 224 000 so'm/oy | [H] |
| Yillik chegirma va aksiyadan keyin sof ARPU | **≈ 200 000 so'm/oy (~$16)** | [F] |
| Bepuldan pullikka o'tish | Faollashgan do'konlarning 15–25% i | [F] |
| Oylik churn (pullik, logo) | Bazaviy **4%**; yomon 6%; maqsad 2,5% | [F]. SMB SaaS uchun 3–7% oylik, so'nggi o'rtacha ~4–6% [Y: venasolutions.com, lennysnewsletter.com, saastr.com] |
| Qo'llab-quvvatlash xodimi xarajati | 7 mln so'm/oy (ish haqi + soliq) | [F]. O'rtacha ish haqi ~6 mln so'm/oy [T: NIQ] |
| Bitta xodim xizmat ko'rsatadigan pullik do'konlar | 250 | [F] |
| Server | Bitta VPS ~€5–10/oy yuzlab do'konni ko'taradi; DB, zaxira, monitoring bilan 500 do'konga ~€60/oy deb olamiz | [F]. Hetzner narxlari 2026 da oshgan, CX22 ~€4–5/oy [Y: betterstack.com, bitdoze.com] |
| To'lov qabul qilish komissiyasi | 2% | [F] (Payme/Click merchant shartlari tekshirilmagan [N]) |
| AI (chekdan kirim) va SMS | Biznes/Tarmoq uchun o'rtacha 15 000 so'm/oy, umumiy o'rtacha ~6 000 | [F] |

**Har bir pullik do'kon uchun oylik tannarx (COGS)**

| Modda | So'm/oy | Hisob |
|---|---|---|
| Qo'llab-quvvatlash | 28 000 | 7 mln / 250 [H] |
| Server va zaxira | ~2 000 | €60 × ~15 000 / 500 [H, kurs €1≈15 000 so'm [F]] |
| To'lov komissiyasi | 4 000 | 2% × 200 000 [H] |
| AI, SMS, Telegram | 6 000 | [F] |
| **Jami** | **≈ 40 000** | |
| **Yalpi marja** | **≈ 80%** | (200 000 − 40 000) / 200 000 [H] |

Xulosa: server xarajati deyarli ahamiyatsiz. **Yalpi marjani qo'llab-quvvatlash belgilaydi.** Agar xodim 250 emas, 100 do'konga yetsa, marja ~68% ga tushadi [H].

**CAC (bitta pullik mijozni jalb qilish narxi)**

| Kanal | Hisob | CAC | Belgi |
|---|---|---|---|
| To'g'ridan-to'g'ri (dala agenti): faraz | Agent 6 mln/oy + transport 1 mln = 7 mln so'm/oy; oyiga 40 ta namoyish → 20 ta faollashtirish → shundan ~25% pullik = 5 ta pullik do'kon | – | [F] |
| ↳ xarajat faqat pullik mijozlarga bo'linsa | 7 mln / 5 ≈ **1 400 000 so'm** | yuqori | [H] |
| ↳ agent uskuna to'plami ham sotsa (to'plam foydasi 870k CAC'ni qoplaydi) | (7 mln − 5 × 870k) / 5 ≈ **530 000 so'm** | o'rta | [H] |
| Diler | 30% × 200k × 12 oy = 720 000 so'm, lekin 12 oyga bo'lingan va faqat to'lov kelganda | 720 000 (kechiktirilgan) | [H] |
| Telegram / tavsiya | Reklama + 1 oy bepul (2 × 200k tannarxda ~80k) | **≈ 200 000 so'm** | [F] |
| **Aralash (12-oy oxiriga)** | to'g'ridan-to'g'ri 30%, diler 40%, Telegram/tavsiya 30% | **≈ 500 000 so'm** | [H/F] |

Muhim: to'g'ridan-to'g'ri savdo faqat bepul tarif bilan yopilsa juda qimmat (1,4 mln). Agentni **pullik tarif yoki uskuna to'plami** sotishga undash kerak.

**LTV, qoplanish va ssenariylar**

| Ssenariy | Churn | O'rtacha umr | Oylik hissa (ARPU × marja) | LTV | LTV/CAC (CAC = 500k) | CAC qoplanishi |
|---|---|---|---|---|---|---|
| Yaxshi | 2,5% | 40 oy | 160 000 | **6,4 mln so'm** | 12,8 | 3,1 oy |
| Bazaviy | 4% | 25 oy | 160 000 | **4,0 mln so'm** | 8,0 | 3,1 oy |
| Yomon | 6%, marja 68% | 16,7 oy | 136 000 | **2,3 mln so'm** | 4,5 | 3,7 oy |

[H]: LTV = ARPU × marja / churn. Hamma ssenariyda LTV/CAC > 3, ya'ni model ishlaydi, **agar** ARPU 200 000 ga yetsa va churn 6% dan oshmasa. Bu ikki raqam 1–2 chorakda haqiqiy ma'lumot bilan almashtirilishi kerak.

**Zararsizlik nuqtasi [F]:** doimiy xarajatlar (3 dasturchi + 1 savdo + 1 qo'llab-quvvatlash + ofis/transport) ≈ 60 mln so'm/oy deb olinsa, 60 mln / 160 000 ≈ **375 pullik do'kon** kerak. Bu 12 oylik rejadagi maqsadga (400) yaqin.

---

## 5. Bozorga chiqish (go-to-market)

### 5.1 Bosqichlar

1. **Plyaj boshi (0–3 oy): bitta tuman, 30–50 do'kon.** Hozirgi do'kon (pilot) atrofidagi bozor va mahallalar. Egasi o'zi yoki 1 agent bilan. Maqsad: bepuldan pullikka o'tish va churnni o'lchash, 3–5 ta video-sharh yig'ish. Fiskal hamkor bo'yicha muzokara.
2. **Takrorlash (4–6 oy): 2–3 tuman + Toshkent, 1–2 diler.** O'rnatish yo'riqnomasi, 15 daqiqalik o'qitish videosi, import (CSV/Excel) tayyor bo'lsin (`pos-uzbekistan.md` #11).
3. **Kengayish (7–12 oy): 4–6 viloyat, 5+ diler, 1 distribyutor yoki to'lov hamkori.**

Halyk ma'lumotiga ko'ra Toshkent aylanmaning 27% i, 5 ta yirik hudud 61% [T]. Shuning uchun Toshkent + Farg'ona vodiysi + Samarqand ustuvor. YaTT soni ham Toshkent, Farg'ona, Samarqandda eng ko'p [T: stat.uz].

### 5.2 Kanallar

| Kanal | Qanday ishlaydi [F] | Afzallik | Xavf | Vaqt |
|---|---|---|---|---|
| **To'g'ridan-to'g'ri dala savdosi** (bozorlar, ulgurji bozorlar atrofi, tuman markazlari) | Agent planshet/noutbukda 10 daqiqalik namoyish: blok/dona, nasiya, telefondan tushumni ko'rish. Ertasi kuni o'rnatish | Mahsulotni tez o'rganamiz, ishonch | Qimmat CAC (4.5) | 0–12 oy |
| **Dilerlar** (kassa uskunasi sotuvchilari, OLX'dagi "kassa aparat" sotuvchilar, kompyuter ustalari) | 4.4 dagi ulush; demo to'plam, sertifikat, 1-darajali qo'llab-quvvatlash | Ular allaqachon do'kon egalari bilan uchrashadi; OLX'da ko'p [Y] | Sifat nazorati, raqobatchini ham sotadi | 4–12 oy |
| **Ichimlik distribyutorlari** (Coca-Cola, Pepsi bottlerlari, mahalliy suv/pivo distribyutorlari) | Agent har hafta do'konga keladi. Taklif: do'kon "qoldiq/buyurtma ro'yxati"ni distribyutorga ixtiyoriy ulaydi, distribyutor do'konga 2–3 oy obunani to'laydi yoki chegirma beradi | Ichimlik yo'nalishi aynan bizniki; distribyutor sotuv ma'lumotiga muhtoj (NIQ bozorni hozirgina o'lchashni boshlagan [T]) | Katta kompaniyalar bilan uzoq muzokara; do'kon ma'lumoti maxfiyligi (rozilik shart, `docs/legal`); Smartup kabi SFA tizimlari bilan raqobat | 6–12 oy (pilot bitta mahalliy distribyutor bilan) |
| **Banklar va to'lov tashkilotlari** (Payme Business, Click, Uzum, TBC, UZCARD/HUMO) | Ularning merchant ilovasi/terminali bilan integratsiya + "kassa dasturi" sifatida tavsiya; daromad bo'lish | Payme Business 73 000+ kompaniya [Y]; Billz + TBC namunasi [Y]; CDTI + UZCARD paketi [Y] | Bizga kichik kompaniya sifatida kirish qiyin; integratsiya hujjatlari topilmagan [N, `pos-uzbekistan.md`] | 6–12 oy |
| **Fiskal hamkor** (reyestrdagi virtual kassa provayderi) | Ularning mijoziga ombor/nasiya/egasi ilovasi; bizning mijozga ularning fiskal xizmati | Ikki tomonlama savdo, fiskal bo'shliqni yopadi | Provayder reyestrdan chiqarilishi mumkin (E-POS misoli [Y]) | 1–2 chorak |
| **Telegram marketing** | Kanal "Do'kon egasi uchun" (narx, soliq yangiliklari, markirovka), qisqa videolar, viloyat do'konchilar guruhlarida tavsiya, botda bepul hisobot demo | Arzon; Telegram aholining 70%+ i [Y: trade.gov] | Spam obro'ni buzadi | 0–12 oy |
| **Tavsiya dasturi** | 1 oy + 1 oy (4.4) | Kichik do'konlarda og'zaki tavsiya kuchli [F] | – | 3–12 oy |

### 5.3 O'rnatish va onboarding xizmati

- **"Birinchi kun" ro'yxati:** o'rnatish → tovarlarni import (yoki skaner bilan tez kiritish) → kassir PIN → birinchi sotuv → egasining telefonini QR bilan ulash → Telegram botni ulash → birinchi Z-hisobot. Maqsad: **48 soat ichida faollashish** (faollashgan do'kon = 7 kun ichida 3+ kun sotuv qilgan) [F].
- **14-kun qo'ng'irog'i:** muammolar, pullik tarif taklifi.
- **Qo'llab-quvvatlashni arzonlashtirish:** diagnostika (printer, sinxron, litsenziya holati) egasining ilovasida va masofadan ko'rinishi (`pos-uzbekistan.md` #15); o'zbekcha video yo'riqnomalar; Telegram'da tez javob shablonlari.

---

## 6. Himoya (moat), xavflar va SWOT

### 6.1 Himoya omillari

1. **Haqiqiy offline-first + native Windows kassa.** Raqobatchilar oflaynni asosan to'lov qatlamida cheklaydi (`pos-global.md`). Kichik shaharlarda internet uzilishi bizning eng aniq farqimiz [F].
2. **Ichimlik/oziq-ovqat domeni:** blok/dona, tannarx snapshot'i, DataMatrix, nasiya, kassir tannarxni ko'rmaydi. Global POS'larda bu kam [`pos-uzbekistan.md`].
3. **Ma'lumot va odat:** nasiya tarixi, ta'minotchi qarzi, kunlik Telegram hisobot. Bir yildan keyin ko'chish qiyin (switching cost) [F].
4. **Arzon xizmat ko'rsatish arxitekturasi:** server xarajati deyarli nol (4.5). Bu raqobatchidan arzonroq narxda ham foydali bo'lishga imkon beradi.
5. **Kanal munosabatlari** (dilerlar, distribyutorlar): vaqt bilan to'planadi, nusxalab bo'lmaydi.

Zaif himoya: funksiyalarni nusxalash oson. Billz yoki bank ekotizimi bepul kichik do'kon tarifini chiqarsa, narx ustunligi yo'qoladi.

### 6.2 Xavflar

| Xavf | Ehtimol | Ta'sir | Kamaytirish |
|---|---|---|---|
| **Fiskal qoidalar o'zgarishi** (reyestr, MXIK, markirovka, UzQR) | Yuqori (2026 da E-POS va Uzkass-185 chiqarildi [Y]) | Yuqori | Fiskalni adapter orqali (`FiscalProvider`), kamida 2 provayder; fiskal da'voni faqat integratsiya tayyor bo'lgach qilish; buxgalter.uz / soliq.uz kuzatuvi |
| **Fiskal integratsiya yo'qligi** | Hozir mavjud | Yuqori (fiskalga majbur do'kon tanlamaydi) | 1-chorakda hamkor; shungacha "mavjud kassangiz yonida" pozitsiyasi |
| **Piratlik** (desktop buzilgan nusxa) | O'rta | Past–o'rta | Asosiy kassa bepul; pul serverdagi qiymat uchun olinadi; litsenziya tekshiruvi oflaynga zarar bermasin |
| **Qo'llab-quvvatlash xarajati** | Yuqori | Yuqori (marja) | Diagnostika, video yo'riqnomalar, dilerlar 1-darajada; KPI "murojaat / do'kon / oy" |
| **Uskuna nosozligi** (monoblok, printer, tok uzilishi) | O'rta | O'rta (do'kon to'xtaydi = churn) | Zaxira monoblok, bitta standart printer modeli, `synchronous=FULL` va avtomatik zaxira (bor), UPS tavsiyasi |
| **Bepul vositalar bilan raqobat** (Daftar kabi bepul ilovalar, Excel, bank ilovalari) | Yuqori | O'rta | Bepul tarifimiz ulardan kuchliroq bo'lsin; pullik qiymat egasining nazorati bo'lsin |
| **Yirik o'yinchi narxni tushirishi** (Billz, bank ekotizimi) | O'rta | Yuqori | Segment B ga chuqur domen; kanal munosabatlari; past xarajat |
| **Churn (do'kon yopilishi)** | Yuqori: kichik do'konlar tez yopiladi | O'rta | Yillik to'lov chegirmasi; churnni "do'kon yopildi" va "raqobatchiga o'tdi" deb ajratib o'lchash |
| **Shaxsiy ma'lumotlar** (nasiya mijozlari) | O'rta | O'rta | `docs/legal` tavsiyalari; botda mijoz ismini kamaytirish |
| **Jamoa va CI resurslari** (lokal build yo'q, GitHub Actions billing chegarasi) | O'rta | O'rta (reliz kechikadi) | Billing chegarasini oldindan nazorat qilish; reliz kalendari |
| **Valyuta kursi** (uskuna dollarda, obuna so'mda) | O'rta | Past–o'rta | Uskuna narxini har chorak yangilash; obunani yiliga bir marta indeksatsiya |

### 6.3 SWOT

| **Kuchli tomonlar** | **Zaif tomonlar** |
|---|---|
| To'liq offline Windows kassa, native, tez | Haqiqiy fiskal integratsiya yo'q |
| Blok/dona, DataMatrix, nasiya, ta'minotchi qarzi: oziq-ovqat/ichimlik domeni | Brend tanilmagan, mijozlar bazasi kichik |
| Egasi uchun mobil ilova + Telegram bot + AI kirim | Ko'p do'kon (filial, transfer) hali yo'q |
| Juda past server xarajati | Kichik jamoa, qo'llab-quvvatlash tajribasi yo'q |
| O'zbekcha interfeys | Faqat Windows desktop (planshet/Android kassa yo'q) |
| **Imkoniyatlar** | **Tahdidlar** |
| Formallashuv: onlayn-KKM, cashback, UzQR, Asl Belgisi | Fiskal va markirovka qoidalarining tez o'zgarishi |
| 87% an'anaviy savdo, raqamlashmagan [T] | Billz va bank ekotizimlarining narx bosimi |
| Distribyutorlarga sotuv ma'lumoti kerak | Kichik do'konlar yopilishi va konsolidatsiya (modern trade o'sishi) |
| Billz va Poster bilan narx bo'shlig'i (120–200 ming so'm) | Piratlik, bepul ilovalar |
| Qirg'iziston va Qozog'istonga keyinroq chiqish | Uskuna narxining valyutaga bog'liqligi |

---

## 7. 12 oylik biznes rejasi va KPI

Boshlanish: 2027 yil yanvar [F]. Hamma maqsadlar faraz, har chorak oxirida qayta ko'rib chiqiladi.

| Chorak | Asosiy ishlar | KPI maqsadlari (chorak oxiriga) |
|---|---|---|
| **1-chorak (yan–mar)**: isbot | 30 ta do'kon egasi bilan intervyu (JTBD, to'lashga tayyorlik, fiskal holat); fiskal hamkor bilan shartnoma va integratsiya boshlanishi; tarif va to'lov (Payme/Click) saytda; shartlardagi `{{TARIFLAR}}` to'ldirilishi (yurist bilan); import, diagnostika, onboarding ro'yxati; 1 dala agenti | Faollashgan do'konlar **60**; pullik **15**; MRR **2,5 mln so'm**; faollashish ≤ 48 soat (80% hollarda); murojaatlar ≤ **3 / do'kon / oy**; NPS ≥ 30 (n ≥ 20) |
| **2-chorak (apr–iyun)**: takrorlash | Fiskal integratsiya relizi (1 provayder); uskuna to'plami va bo'lib to'lash; 2 diler; Telegram kanal; tavsiya dasturi; yillik tarif | Faollashgan **200**; pullik **70**; MRR **13 mln so'm**; oylik churn ≤ **5%**; murojaatlar ≤ 2; bepuldan pullikka o'tish ≥ 20% |
| **3-chorak (iyul–sen)**: kengayish | 5 diler, 3 viloyat; 1 mahalliy ichimlik distribyutori bilan pilot; to'lov tashkiloti yoki bank bilan muzokara; ko'p do'kon (Tarmoq) MVP; UzQR to'lov turi | Faollashgan **450**; pullik **200**; MRR **38 mln so'm**; churn ≤ 4%; NPS ≥ 40; aralash CAC ≤ 600 000 so'm |
| **4-chorak (okt–dek)**: masshtab | 8+ diler, 5–6 viloyat; Tarmoq tarifi sotuvda; distribyutor pilot natijasi asosida kengayish yoki to'xtatish; 2-fiskal provayder; 2028 yil rejasi va (kerak bo'lsa) investitsiya | Faollashgan **900**; pullik **400**; MRR **80 mln so'm** (ARPU 200k); churn ≤ **4%**; murojaatlar ≤ **1,5 / do'kon / oy**; NPS ≥ 45; yalpi marja ≥ 75%; zararsizlikka yaqin (4.5) |

**KPI ta'riflari:**
- **Faollashgan do'kon**: so'nggi 7 kunning kamida 3 kunida sotuv sinxronlangan do'kon. Serverdagi `sync_outbox` push ma'lumotidan hisoblanadi.
- **Pullik do'kon**: to'langan davri faol bo'lgan do'kon (sinov hisobga olinmaydi).
- **MRR**: oylik takrorlanuvchi daromad; yillik to'lov 12 ga bo'linadi; uskuna va o'rnatish kirmaydi.
- **Churn**: oy boshidagi pullik do'konlardan oy davomida to'lamaganlar ulushi. "Do'kon yopildi" va "boshqa tizimga o'tdi" alohida.
- **NPS**: har chorak, botda bitta savol (0–10).
- **Murojaat / do'kon / oy**: Telegram, telefon va joyiga borish murojaatlari / faol do'konlar.
- **Qo'shimcha**: CAC kanal bo'yicha, CAC qoplanish muddati, uskuna nosozligi (har 100 to'plamga), o'rtacha javob vaqti.

**To'xtash/burilish mezonlari [F]:**
- 2-chorak oxirida bepuldan pullikka o'tish < 10% bo'lsa: narx yoki paket noto'g'ri, intervyuga qaytish.
- Churn ikki chorak ketma-ket > 7% bo'lsa: mahsulot sifati yoki segment noto'g'ri; kengayishni to'xtatish.
- Murojaat > 4 / do'kon / oy bo'lsa: yangi sotuvni sekinlashtirib, barqarorlikka e'tibor.

---

## 8. Egasi bilan hal qilinishi kerak

1. Bepul tarif chegarasi (1 kassa, 30 kun bulut tarixi) va hozirgi foydalanuvchilar uchun imtiyoz muddati.
2. Narxlar (149k / 249k / 199k) va yillik chegirma (2 oy bepul): dastlabki 30 intervyudan keyin tasdiqlash.
3. Fiskal hamkor tanlovi (faqat joriy reyestrdan) va daromad bo'lish modeli.
4. Uskuna to'plami: kim sotadi (biz yoki diler), standart printer modeli, zaxira monoblok soni, bo'lib to'lash hamkori.
5. Diler shartlari (30% / 15%) va birinchi dilerlar.
6. Distribyutor bilan ma'lumot almashinuvi: do'kon roziligi va qaysi ma'lumot (faqat qoldiq/buyurtma, sotuv summasi emas).
7. Jamoa: dala agenti va qo'llab-quvvatlash xodimini qachon yollash.
8. Yuridik: shartlardagi to'lov, qaytarish, avtomatik uzaytirish bandlari (`shartlar-draft.md` 10-bo'lim), Operatorning o'z to'lovlari uchun virtual kassa va e-hisob-faktura.

## 9. Ishonchlilik va bo'shliqlar

- **Topilmadi [N]:** 2025–2026 yillar uchun onlayn-KKM va virtual kassalarning umumiy soni; o'rnatilgan POS-terminallar soni (CBU jadvallari o'qilmadi); Smartup, iiko, 1C (O'zbekiston), Multikassa, Payme/Click merchant narxlari; 2D skaner va tortma narxlari; Coca-Cola/Pepsi bottlerlarining O'zbekistondagi do'konlar soni; Tojikiston fiskal talablari; muddatli to'lov xizmatlari shartlari.
- OLX e'lonlari tez o'chiriladi: 149 000 va 199 000 so'm/oy raqamlari faqat qidiruv parchasidan [Y].
- stat.uz relizlari bir-biriga zid (YaTT soni). Korxona soni "do'kon soni" emas.
- Poster narxlarining qaysi biri yillik ekani sahifada aniq yozilmagan.
- Hetzner narxlari 2026 yilda ikki marta oshgan. Server xarajati bo'yicha xulosa (ahamiyatsiz) narx 3–5 barobar oshsa ham o'zgarmaydi [H].
- Hamma unit-iqtisodiyot raqamlari faraz. Haqiqiy churn, ARPU va murojaatlar soni 1–2 chorakda o'lchanishi kerak.
- Qidiruvlarda egasining shaxsiy ma'lumoti ishlatilmagan.

## Manbalar

**Bozor va statistika**
- stat.uz, savdo sohasidagi korxonalar (2025-01-01): https://stat.uz/ru/press-tsentr/novosti-goskomstata/66247-savdo-sohasida-153-mingdan-ziyod-korxona-faoliyat-yuritmoqda-2
- stat.uz, YaTT soni (2026-10-01): https://stat.uz/ru/press-tsentr/novosti-goskomstata/70950-zbekistonda-yattlar-soni-357-9-mingtani-tashkil-etdi-ajsi-ududlar-etakchi-3 ; (2026-07-01) https://stat.uz/ru/press-tsentr/novosti-goskomstata/69705-zbekistonda-yattlar-soni-375-mingdan-oshdi-ajsi-ududlar-etakchi-3 ; (2026-04-01) https://stat.uz/ru/press-tsentr/novosti-goskomstata/68123-zbekistonda-yattlar-soni-324-mingdan-oshdi-ajsi-ududlar-etakchi-3
- stat.uz, chakana savdo relizlari: https://stat.uz/img/news/ichki-savdo-press-reliz-eng_p49606.pdf , https://stat.uz/img/news/savdo_en_10_2026.pdf
- gov.uz/soliq, YaTT faoliyat turlari bo'yicha (2024-01-01): https://gov.uz/soliq/news/view/14304
- Halyk Finance, "Розничная торговля Узбекистана" (2026-07-29): https://halykfinance.kz/download/files/analytics/Retail_trade_Uzbekistan_29_July_2026.pdf
- NIQ BevAl Uzbekistan snapshot (2026-08): https://nielseniq.com/wp-content/uploads/sites/4/2026/08/NIQ_BevAl_Uzbekistan-snapshot-infographic.pdf
- Onlayn-KKM (2021): https://www.spot.uz/ru/2021/06/30/cass/ ; ishlatilmayotgan kassalar (2020): https://kun.uz/en/news/2020/08/05/state-tax-committee-more-than-40-of-the-installed-online-cash-registers-are-not-being-used
- Reyestr o'zgarishlari: https://gov.uz/ru/soliq/news/view/159141
- Naqdsiz to'lovlar: https://kpmg.com/uz/en/insights/2026/09/overview-of-payment-organizations.html , https://daryo.uz/en/2026/02/09/bank-cards-exceed-68mn-in-uzbekistan-amid-rapid-expansion-of-digital-payments/ , https://www.euronews.com/business/2026/01/23/uzbekistan-sees-lower-shadow-economy-share-as-cashless-payments-rise
- Soliq cashback: https://kun.uz/en/news/2026/02/04/uzbekistan-pays-out-over-uzs-15-trillion-in-tax-cashback-in-2025
- Asl Belgisi: https://buxgalter.uz/oz/publish/doc/text217805_onlayn-nkt_chekida_belgilangan_tovar_2026_yilda_sotuvchilar_uchun_nimalar_uzgardi , https://gov.uz/oz/soliq/news/view/126254 , https://kun.uz/en/news/2026/12/23/uzbev-urges-government-to-exempt-bottled-water-and-beverages-from-mandatory-digital-labeling-66095
- Payme Business (73 000+ kompaniya): https://www.spot.uz/ru/2024/02/27/payme-business/
- Coca-Cola İçecek O'zbekistonda: https://www.cci.com.tr/en/cci-at-a-glance/news-from-us/coca-cola-icecek-inaugurates-4th-plant-in-uzbekistan-totaling-its-investments-to-500-million-usd

**Markaziy Osiyo**
- Qozog'iston KKM: https://www.zakon.kz/obshestvo/6505501-kak-izmenilis-kassy-i-cheki-v-kazakhstane.html , https://www.gov.kz/memleket/entities/kgd/press/news/details/1147288?lang=ru
- Webkassa narxlari: https://1cbit.kz/1csoft/webkassa-dlya-kazakhstana/ , https://satu.kz/Kkm-kassa.html
- Qirg'iziston KKM: https://kaktus.media/doc/521770_skolko_v_kyrgyzstane_kkm_aktyalnye_cifry.html , https://24.kg/ekonomika/348801_nalogovaya_slujbakr_razyyasnila_kto_doljen_primenyat_kkm_ettn_iesf/amp/

**Raqobatchilar va narxlar**
- Billz: https://billz.io/prices
- Poster: https://joinposter.com/en/pricing ; hamkorlik: https://joinposter.com/en/partner ; Multikassa: https://joinposter.com/en/applications/multikassa
- MoySklad: https://www.moysklad.ru/subscription-2026/
- Multikassa + MoySklad: https://www.spot.uz/oz/2024/04/23/multikassa/
- Smart Business / CDTI: https://www.spot.uz/ru/2026/02/12/cdti/ , https://www.spot.uz/ru/2025/06/19/smart-business/
- HUMO terminal aksiyasi: https://www.spot.uz/ru/2026/03/17/humo/ ; Ipotekabank POS ijara: https://www.ipotekabank.uz/en/business/acquiring/pos/
- OLX e'lonlari: https://www.olx.uz/d/obyavlenie/kassa-aparat-monoblok-xprinet-orbit-skaner-jowi-iiko-clopos-linko-ID4jmIm.html , https://www.olx.uz/d/obyavlenie/kassovaya-programma-dlya-roznicy-i-optovoj-torgovli-regos-programma-ID4odHw.html , https://www.olx.uz/d/obyavlenie/kafe-va-restoran-uchun-octopos-pos-1-oy-bepul-sinang-ID4qMB5.html
- Xprinter narxlari: https://uzum.uz/uz/shop/posprinters , https://glotr.uz/uz/xprinter-xp-58iih-termal-printerini-qabul-qilish-p-557193/
- 1C (RF narxlari, taqqoslash uchun): https://infostart.ru/journal/news/mir-1s/obzor-tsen-na-otdelnye-produkty-i-servisy-1s-v-2026-godu_2646932/

**Unit-iqtisodiyot benchmarklari**
- SMB SaaS churn: https://www.venasolutions.com/blog/saas-churn-rate , https://www.lennysnewsletter.com/p/what-is-good-monthly-churn , https://www.saastr.com/which-is-the-churn-benchmark-for-saas
- Hetzner narxlari 2026: https://betterstack.com/community/guides/web-servers/hetzner-cloud-review/ , https://www.bitdoze.com/hetzner-cloud-cost-optimized-plans/
