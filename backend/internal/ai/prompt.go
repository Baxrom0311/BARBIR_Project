package ai

// receiptPrompt is the instruction sent with the photos. Output language of values stays as printed on the
// document; the schema keys are fixed. Validation happens in our code, so the model is told NOT to calculate.
const receiptPrompt = `Bu do'kon uchun xarid cheki yoki nakladnoy (ta'minotchidan kirim hujjati) rasmi (bir nechta rasm bo'lsa, ular bitta hujjatning sahifalari). Matn o'zbek (lotin/kirill) yoki rus tilida bo'lishi mumkin.
FAQAT bitta JSON obyekt qaytaring, boshqa matn yoki izoh yo'q, markdown ham yo'q:
{"doc_type":"chek|nakladnoy|boshqa","supplier":str|null,"date":"YYYY-MM-DD"|null,"currency":"UZS",
 "items":[{"name":str,"qty":number|null,"unit":"dona|kg|litr|blok|boshqa","unit_price":number|null,"total":number|null,"unit_confidence":0..1}],
 "discount":number,"total":number|null,"confidence":0..1,"unclear":[str]}
Qoidalar:
- Raqamlarni aynan hujjatdagidek oling, hech narsani hisoblamang va taxmin qilmang. O'qib bo'lmagan qiymatni null qoldiring va "unclear" ga qisqa izoh yozing.
- Har bir tovar qatori uchun bitta element. Sarlavha, QQS/soliq, kassir, to'lov turi, bank rekvizitlari, "Itogo" kabi qatorlarni tovar qilmang.
- Raqamlardagi bo'shliq va nuqta/vergul ming ajratgichdir: "12 500" yoki "12.500,00" so'm -> 12500. Kasr faqat miqdorda (masalan kg: 2,35 -> 2.35).
- Pul so'mda, butun son. Chegirma (skidka) bo'lsa "discount" ga musbat butun son yozing, bo'lmasa 0. "total" - to'lanadigan yakuniy summa (chegirmadan keyin).
- "unit": dona (шт), kg (кг), litr (л), blok (blok/коробка/упаковка/ящик), aniq bo'lmasa "boshqa". Birlik aniq o'qilmasa "unit_confidence" ni past qo'ying.
- Tovar nomini hujjatdagidek yozing (hajm/og'irlikni, masalan 1.5L, tushirib qoldirmang).
- Sana YYYY-MM-DD ko'rinishida; yil aniq bo'lmasa null.
- "confidence" - umumiy ishonchingiz (0..1).`
