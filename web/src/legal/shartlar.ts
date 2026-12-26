// Structured public version of docs/legal/shartlar-draft.md (see web/README-legal.md).
// Lawyer notes and the draft banner are intentionally NOT copied here.
import type { LegalDoc } from './engine'

export const SHARTLAR: LegalDoc = {
  slug: 'shartlar',
  title: 'Foydalanish shartlari va ommaviy oferta',
  sections: [
    { title: "Tomonlar va ma'lumotlar", blocks: [
      { t: 'p', x: "Matn davlat tilida (o'zbek, lotin) yozilgan; boshqa tillardagi tarjimalar faqat qulaylik uchun." },
      { t: 'p', x: `1.1. Xizmat ko'rsatuvchi: **{{OPERATOR_NAME}}** (keyingi o'rinlarda "Operator" yoki "Biz"), STIR (INN): {{INN}}, huquqiy shakli: {{HUQUQIY_SHAKL}}{{SANA_Q}}, manzil: {{ADDRESS}}{{TELEFON_Q}}, e-pochta: {{EMAIL}}{{TELEGRAM_Q}}{{BANK_Q}}, veb-sayt: baribiz.uz.` },
      { t: 'p', x: `1.2. Foydalanuvchi ("Do'kon" yoki "Siz"): xizmatdan ro'yxatdan o'tgan va shu shartlarni qabul qilgan jismoniy yoki yuridik shaxs, odatda do'kon egasi.` },
      { t: 'p', x: `1.3. Bu hujjat Fuqarolik kodeksining ommaviy oferta qoidalariga muvofiq har qanday shaxsga yo'naltirilgan taklifdir.` },
    ] },
    { title: 'Qabul qilish (akseptlash)', blocks: [
      { t: 'p', x: `2.1. Siz ro'yxatdan o'tishda "Shartlar va maxfiylik siyosati bilan tanishdim va roziman" katagini belgilasangiz yoki xizmatdan foydalanishni boshlasangiz, shartlar qabul qilingan hisoblanadi.` },
      { t: 'p', x: `2.2. Rozilik vaqti va shartlar versiyasi tizimda saqlanadi va isbot sifatida ishlatilishi mumkin.` },
    ] },
    { title: 'Xizmat tavsifi', blocks: [
      { t: 'p', x: `Xizmat quyidagilardan iborat (aniq holatda, bugungi kunga ko'ra):` },
      { t: 'p', x: `3.1. **Kassa dasturi (Windows)** - savdo, ombor, kirim-chiqim, qarz daftari. Hozir **bepul**. Dastur internetsiz ham ishlaydi.` },
      { t: 'p', x: `3.2. **Bulutli sinxronizatsiya** - ma'lumotlar serverga yuboriladi va telefon ilovasi orqali ko'rinadi.` },
      { t: 'p', x: `3.3. **Telefon ilovasi** - ombor, inventarizatsiya, egasi uchun hisobotlar.` },
      { t: 'p', x: `3.4. **Telegram bot** - hisobotlar va ogohlantirishlar yuborish.` },
      { t: 'p', x: `3.5. **Chekdan kirim (sun'iy intellekt)** - chek/nakladnoy rasmini yuborsangiz, matn avtomatik o'qiladi va kirim **qoralamasi** hosil bo'ladi. Qoralama siz tasdiqlamaguncha omborga qo'shilmaydi.` },
      { t: 'p', x: `3.6. **Pullik tariflar** keyinchalik e'lon qilinishi mumkin. Narx, tarif tarkibi va to'lov tartibi e'lon qilingach, baribiz.uz saytida ko'rsatiladi; bepul funksiyalarning ayrimlari pullik bo'lishi mumkin; bu haqda kamida {{OGOHLANTIRISH_KUNLARI}} kun oldin xabar beramiz. Hozirgi bepul tarifda hech qanday to'lov yechilmaydi.` },
      { t: 'p', x: `3.7. Reja qilingan, ammo hali ishlamaydigan imkoniyatlar ("Tez orada") va'da emas; ularning chiqish muddati kafolatlanmaydi.` },
    ] },
    { title: 'Soliq va fiskal ogohlantirish', blocks: [
      { t: 'p', x: `4.1. **Dastur hozircha cheklarni fiskallashtirmaydi** (soliq organlariga onlayn yubormaydi) va Soliq qo'mitasi bilan integratsiyaga ega emas.` },
      { t: 'p', x: `4.2. Do'kon o'z soliq, kassa apparati (virtual kassa), hisobot va boshqa majburiyatlari uchun o'zi to'liq javobgar. Dasturning hisobotlari rasmiy buxgalteriya/soliq hujjati o'rnini bosmaydi.` },
    ] },
    { title: 'Hisob va xavfsizlik', blocks: [
      { t: 'p', x: `5.1. Ro'yxatdan o'tishda to'g'ri ma'lumot kiriting. Parolingizni sir saqlang; hisobingizdagi harakatlar uchun Siz javobgarsiz.` },
      { t: 'p', x: `5.2. Har bir qurilma alohida token bilan ulanadi; yo'qolgan qurilmani hisobingizdan o'chirib (bekor qilib) qo'yishingiz mumkin. Xodimlarga ruxsatlar (PIN va rollar) uchun Siz javobgarsiz.` },
      { t: 'p', x: `5.3. Hisobingiz buzilganini sezsangiz, bizga darhol {{EMAIL}} orqali xabar bering.` },
    ] },
    { title: 'Ruxsat etilmagan foydalanish', blocks: [
      { t: 'p', x: `Quyidagilar taqiqlanadi: qonunga zid faoliyat; xizmatni buzishga, tizimga ruxsatsiz kirishga yoki yuklamani sun'iy oshirishga urinish; boshqalarning hisobidan foydalanish; xizmatni qayta sotish yoki kodini ochishga urinish (qonun ruxsat bergan hollardan tashqari); sun'iy intellekt funksiyasiga qonunga zid yoki boshqa shaxslarning shaxsiy ma'lumotlarini ortiqcha o'z ichiga olgan hujjatlarni yuklash. Buzilganda hisobni cheklash yoki o'chirish huquqi saqlanadi.` },
    ] },
    { title: "Ma'lumotlar egaligi va shaxsiy ma'lumotlar", blocks: [
      { t: 'p', x: `7.1. Do'konning savdo, ombor va boshqa ma'lumotlari **Do'konga tegishli**. Biz ularni faqat xizmatni ko'rsatish uchun qayta ishlaymiz. Siz so'rovingiz bo'yicha ma'lumotlaringizni eksport qilishingiz (CSV/fayl) yoki hisobingizni o'chirishingiz mumkin; muddat: {{MUDDAT_KUN}} kun.` },
      { t: 'p', x: `7.2. Do'kon o'z mijozlarining (masalan, qarz daftaridagi ism va telefon raqamlari) shaxsiy ma'lumotlarini kiritganda, **ularni yig'ish asosi va mijozlarni xabardor qilish Do'kon zimmasida**; Biz ularni Do'kon nomidan va uning ko'rsatmasi bo'yicha qayta ishlaymiz. Mijozlarga namunaviy xabar: "Qarz hisobi yuritish uchun ismingiz va telefon raqamingiz saqlanadi."` },
      { t: 'p', x: `7.3. Biz ma'lumotlarni qanday qayta ishlashimiz [Maxfiylik siyosati](/maxfiylik)da bayon etilgan, u shu shartlarning ajralmas qismi.` },
      { t: 'p', x: `7.4. Xizmatni takomillashtirish uchun faqat jamlangan, shaxssizlantirilgan statistikadan foydalanishimiz mumkin.` },
    ] },
    { title: "Sun'iy intellekt natijalari", blocks: [
      { t: 'p', x: `8.1. Chekdan o'qilgan nomlar, miqdorlar va narxlar **xato bo'lishi mumkin**. Natija har doim Siz tomondan tekshirilib, tasdiqlanishi shart; tasdiqlangan ma'lumot uchun Siz javobgarsiz.` },
      { t: 'p', x: `8.2. Rasmlar matnni o'qish uchun tashqi xizmat ko'rsatuvchiga uzatiladi va Bizda saqlanmaydi ([Maxfiylik siyosati](/maxfiylik)ga qarang).` },
    ] },
    { title: 'Mavjudlik va kafolatsizlik', blocks: [
      { t: 'p', x: `9.1. Biz xizmat uzluksiz ishlashini **kafolatlamaymiz**: texnik ishlar, uchinchi tomon (hosting, tarmoq) nosozliklari, kutilmagan holatlar bo'lishi mumkin. Bepul tarifda xizmat darajasi (SLA) belgilanmaydi.` },
      { t: 'p', x: `9.2. Kassa dasturi internet bo'lmaganda ham ishlaydi; ma'lumotlar internet paydo bo'lganda yuboriladi. Baribir muhim ma'lumotlarning o'z nusxasini saqlashingizni tavsiya qilamiz.` },
      { t: 'p', x: `9.3. Biz ma'lumotlarning kunlik shifrlangan zaxira nusxasini yuritamiz, lekin tiklash muddati va to'liqligi kafolatlanmaydi.` },
    ] },
    { title: "To'lov va qaytarish", blocks: [
      { t: 'p', x: `10.1. Tariflar va narxlar: {{TARIFLAR}} (so'mda, QQS bilan/QQSsiz: {{QQS}}).` },
      { t: 'p', x: `10.2. To'lov usullari: litsenziyalangan to'lov tashkilotlari (Payme, Click, Uzum va boshqalar) orqali. Karta ma'lumotlari Bizda saqlanmaydi.` },
      { t: 'p', x: `10.3. Hisob-faktura/chek: {{HISOB_FAKTURA_TARTIBI}}.` },
      { t: 'p', x: `10.4. Obuna va avtomatik uzaytirish: {{AVTO_UZAYTIRISH}}.` },
      { t: 'p', x: `10.5. Qaytarish: {{QAYTARISH_SIYOSATI}} (masalan, ishlatilmagan to'lov davri uchun {{QAYTARISH_KUN}} kun ichida).` },
    ] },
    { title: "Bekor qilish va to'xtatish", blocks: [
      { t: 'p', x: `11.1. Siz istalgan vaqtda foydalanishni to'xtatib, hisobingizni o'chirishni so'rashingiz mumkin.` },
      { t: 'p', x: `11.2. Biz shartlar buzilganda hisobni cheklashimiz yoki to'xtatishimiz mumkin; imkon bo'lsa, oldindan xabar beramiz va ma'lumotlarni eksport qilish imkonini {{EKSPORT_KUN}} kun saqlaymiz.` },
      { t: 'p', x: `11.3. Hisob o'chirilganda ma'lumotlar [Maxfiylik siyosati](/maxfiylik)dagi muddatlarda o'chiriladi (zaxira nusxalar bundan mustasno, ular belgilangan muddatda o'z-o'zidan yo'qoladi).` },
    ] },
    { title: 'Javobgarlik cheklovi', blocks: [
      { t: 'p', x: `12.1. Biz faqat o'z aybimiz bilan yetkazilgan to'g'ridan-to'g'ri zarar uchun javob beramiz; javobgarlik miqdori so'nggi {{OYLAR}} oyda to'langan summa bilan cheklanadi (bepul tarifda: {{CHEKLOV}}). Ushbu cheklov qonun taqiqlagan hollarda (qasddan yoki o'ta beparvolik bilan yetkazilgan zarar, qonun bo'yicha cheklab bo'lmaydigan javobgarlik) qo'llanilmaydi.` },
      { t: 'p', x: `12.2. Biz yo'qotilgan foyda, bilvosita zarar, noto'g'ri kiritilgan yoki sun'iy intellekt noto'g'ri o'qigan ma'lumot, soliq jarimalari va Do'kon xodimlarining harakatlari uchun javob bermaymiz (qonunga zid bo'lmagan darajada).` },
      { t: 'p', x: `12.3. Ob'ektiv to'siq (fors-major) holatlarida tomonlar javobgarlikdan ozod bo'ladi.` },
    ] },
    { title: "Shartlarni o'zgartirish", blocks: [
      { t: 'p', x: `13.1. Shartlarni o'zgartirishimiz mumkin. Muhim o'zgarishlar haqida kamida {{OZGARISH_KUN}} kun oldin e-pochta, ilova yoki sayt orqali xabar beramiz.` },
      { t: 'p', x: `13.2. Agar rozi bo'lmasangiz, o'zgarish kuchga kirguncha foydalanishni to'xtatib, hisobni o'chirishingiz mumkin; foydalanishni davom ettirsangiz, yangi shartlarni qabul qilgan hisoblanasiz.` },
    ] },
    { title: "Qo'llaniladigan huquq va nizolar", blocks: [
      { t: 'p', x: `14.1. Shartlarga O'zbekiston Respublikasi qonunchiligi qo'llaniladi.` },
      { t: 'p', x: `14.2. Nizolar avval muzokaralar va yozma da'vo orqali ({{DAVO_KUN}} kun) hal qilinadi; kelishilmasa, Operator joylashgan hududdagi vakolatli sudda ({{SUD}}) ko'riladi.` },
    ] },
    { title: 'Aloqa', blocks: [
      { t: 'p', x: `{{OPERATOR_NAME}}, {{ADDRESS}}{{TELEFON_Q}}, e-pochta: {{EMAIL}}{{TELEGRAM_Q}}. Shaxsiy ma'lumotlar bo'yicha murojaatlar: {{MAXFIYLIK_EMAIL}}.` },
    ] },
  ],
}
