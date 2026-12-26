// Structured public version of docs/legal/maxfiylik-draft.md (see web/README-legal.md).
// Lawyer notes and the draft banner are intentionally NOT copied here.
import type { LegalDoc } from './engine'

export const MAXFIYLIK: LegalDoc = {
  slug: 'maxfiylik',
  title: 'Maxfiylik siyosati',
  sections: [
    { title: 'Kim biz', blocks: [
      { t: 'p', x: `Shaxsiy ma'lumotlar operatori: **{{OPERATOR_NAME}}** ({{HUQUQIY_SHAKL}}), STIR {{INN}}, manzil {{ADDRESS}}, e-pochta {{MAXFIYLIK_EMAIL}}{{TELEFON_Q}}. Bu siyosat baribiz.uz sayti, kassa dasturi, telefon ilovasi va Telegram bot uchun amal qiladi.` },
    ] },
    { title: "Qaysi ma'lumotlarni yig'amiz", blocks: [
      { t: 'p', x: `**A. Do'kon egasi (foydalanuvchi) haqida (biz o'zimiz yig'amiz):** ism, telefon raqami, parol (faqat argon2id xesh ko'rinishida, o'zi saqlanmaydi), qurilma ma'lumotlari (qurilma nomi/identifikatori, dastur versiyasi), IP-manzil, kirish vaqtlari, rozilik yozuvi (vaqt va versiya).` },
      { t: 'p', x: `**B. Do'kon ma'lumotlari (Do'kon nomidan qayta ishlanadi):** tovarlar, sotuvlar, ombor qoldig'i, kirim, smena hisobotlari, **qarz daftari** (do'kon mijozlarining ismi va telefon raqamlari, qarz summasi). Mijozlar ma'lumotlarining egasi/yig'uvchisi - Do'kon; biz ularni Do'kon ko'rsatmasi bilan qayta ishlaymiz.` },
      { t: 'p', x: `**C. Chek rasmlari:** "Chekdan kirim" funksiyasida yuborilgan rasm. Rasm Bizda **saqlanmaydi** (faqat matnni o'qish vaqtida uzatiladi); natija qoralama sifatida Sizga qaytadi.` },
      { t: 'p', x: `**D. Veb-sayt:** texnik jurnallar (IP, brauzer, so'rov vaqti) xavfsizlik uchun.` },
      { t: 'p', x: `Biz biometrik, genetik yoki "maxsus" toifadagi ma'lumotlarni (sog'liq, e'tiqod va h.k.) yig'maymiz. Iltimos, qarz daftariga ham bunday ma'lumot kiritmang.` },
    ] },
    { title: 'Nima uchun va qaysi asosda', blocks: [
      { t: 'table', head: ['Maqsad', 'Asos'], rows: [
        ['Hisob yaratish, xizmatni ko\'rsatish, sinxronizatsiya', 'Shartnomani bajarish (foydalanish shartlari)'],
        ['Xavfsizlik, firibgarlikka qarshi, nosozliklarni topish', 'Qonuniy manfaat'],
        ['Ro\'yxatdan o\'tishda va chekni sun\'iy intellektga uzatishda', 'Sizning roziligingiz'],
        ['To\'lov, hisob-faktura, soliq (kelajakda)', 'Qonuniy majburiyat'],
        ['Telegram orqali hisobot', "Sizning roziligingiz (bot'ni ulaganingizda)"],
      ] },
      { t: 'p', x: `Rozilikni istalgan vaqtda qaytarib olishingiz mumkin (quyida 9-bo'lim); bu oldingi qonuniy qayta ishlashga ta'sir qilmaydi.` },
    ] },
    { title: "Ma'lumotlar qayerda saqlanadi", blocks: [
      { t: 'p', x: `Hozirgi holat: ma'lumotlar bazasi **Oracle Cloud** serverida **Frankfurt (Germaniya)** da saqlanadi. Sayt va API trafigi **Cloudflare** orqali o'tadi. Zaxira nusxalar: {{ZAXIRA_JOYI}}.` },
    ] },
    { title: "Chet el xizmat ko'rsatuvchilari (uchinchi tomonlar)", blocks: [
      { t: 'table', head: ['Xizmat', 'Nima uchun', 'Mamlakat', "Qanday ma'lumot"], rows: [
        ['Oracle Cloud', 'Server/hosting', 'Germaniya (Frankfurt)', "Barcha ilova ma'lumotlari"],
        ['Cloudflare', 'Xavfsizlik va tezlashtirish (proksi)', 'AQSh va dunyo tugunlari', "Sayt/API trafigi (IP, so'rovlar)"],
        ["Sun'iy intellekt xizmati (DeepSeek)", 'Chek rasmidan matn o\'qish', 'Xitoy', "Faqat Siz yuborgan chek rasmi; Bizda saqlanmaydi"],
        ['Telegram', 'Hisobotlar yuborish', '{{TELEGRAM_JOYI}}', "Hisobot matni (mijoz ismlari yuborilmaydi)"],
        ["To'lov tashkilotlari", "To'lovlarni qabul qilish (kelajakda)", "O'zbekiston", "To'lov summasi, identifikator"],
      ] },
      { t: 'p', x: `Chekni sun'iy intellektga yuborishdan oldin Sizdan alohida rozilik so'raymiz va rasmda shaxslarning shaxsiy ma'lumotlari bo'lmasligini so'raymiz. Xitoy Vazirlar Mahkamasining tengdosh himoyali davlatlar ro'yxatida **yo'q**, shu sababli bu uzatish faqat Sizning roziligingiz bilan amalga oshiriladi.` },
    ] },
    { title: 'Saqlash muddatlari', blocks: [
      { t: 'ul', x: [
        `Hisob ma'lumotlari: hisob faol ekan va o'chirilgandan keyin {{KUN_HISOB}} kungacha.`,
        `Do'kon ma'lumotlari: hisob o'chirilgunga qadar; o'chirishdan keyin {{KUN_DO_KON}} kun ichida o'chiriladi.`,
        `Zaxira nusxalar: {{KUN_ZAXIRA}} kundan keyin o'chiriladi.`,
        `Texnik jurnallar (IP): {{KUN_JURNAL}} kun.`,
        `Chek rasmlari: saqlanmaydi.`,
        `Qonun talab qilgan hujjatlar: qonunda belgilangan muddatgacha.`,
      ] },
    ] },
    { title: 'Xavfsizlik choralari (amalda mavjudlari)', blocks: [
      { t: 'ul', x: [
        `HTTPS (shifrlangan ulanish).`,
        `Parollar argon2id bilan xeshlanadi.`,
        `Har qurilma uchun alohida, bekor qilinadigan token.`,
        `Kunlik **shifrlangan** zaxira nusxa.`,
        `Foydalanuvchi rollari va PIN bilan ruxsat chegaralash.`,
        `Ma'lumotlar bazasiga kirish cheklangan. {{QOSHIMCHA_CHORALAR}}`,
      ] },
      { t: 'p', x: `Hech bir tizim 100% xavfsiz emas. Buzilish aniqlansa, ta'sirlangan foydalanuvchilarni va zarur bo'lsa vakolatli organni qonunda belgilangan muddatda xabardor qilamiz; ichki maqsadimiz - 24 soat ichida dastlabki xabar, 72 soatda sabab va choralar haqida.` },
    ] },
    { title: "Do'kon mijozlarining ma'lumotlari", blocks: [
      { t: 'p', x: `Qarz daftaridagi mijoz ma'lumotlari uchun Do'kon javobgar: u mijozlarini xabardor qilishi va kerak bo'lsa rozilik olishi shart. Mijoz o'z ma'lumotlari bo'yicha avvalo Do'konga murojaat qiladi; Biz Do'kon so'rovi bilan ma'lumotni tuzatamiz yoki o'chiramiz. Mijoz bevosita Bizga yozsa, so'rovni Do'konga yo'naltiramiz.` },
    ] },
    { title: 'Sizning huquqlaringiz', blocks: [
      { t: 'p', x: `Siz quyidagilarga haqlisiz: ma'lumotingiz haqida bilish va nusxa olish; noto'g'ri ma'lumotni tuzatish (so'rovdan keyin 3 kun ichida bajaramiz); roziligingizni qaytarib olish va ma'lumotlarni o'chirishni talab qilish; faqat avtomatik qarorga qarshi e'tiroz bildirish (10 kun ichida yozma javob); vakolatli organga yoki sudga shikoyat qilish. Murojaat: {{MAXFIYLIK_EMAIL}}. Shaxsingiz tasdiqlangach, so'rovni {{SOROV_KUN}} kun ichida ko'rib chiqamiz.` },
    ] },
    { title: 'Bolalar', blocks: [
      { t: 'p', x: `Xizmat 18 yoshdan kichiklar uchun mo'ljallanmagan.` },
    ] },
    { title: "O'zgarishlar", blocks: [
      { t: 'p', x: `Siyosatni o'zgartirsak, yangi versiya va sanani e'lon qilamiz; muhim o'zgarishlar haqida xabar beramiz.` },
    ] },
    { title: "Aloqa va ro'yxatdan o'tish", blocks: [
      { t: 'p', x: `{{OPERATOR_NAME}}, {{ADDRESS}}, {{MAXFIYLIK_EMAIL}}{{TELEFON_Q}}.` },
    ] },
  ],
}
