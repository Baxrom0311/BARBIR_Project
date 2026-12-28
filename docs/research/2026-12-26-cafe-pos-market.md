# Cafe / fast-food POS market research (2026-12-26)

What cafe POS systems sold in Uzbekistan / CIS offer, and what Bari Biz! lacked after phases 1-3.

## Competitors
- **iiko** (~1000 restaurants in UZ): Uzum Tezkor partnership (2023), Yandex Eats via iiko.biz, cook-screen app (replaces kitchen printers), Get Kiosk self-service.
- **R-Keeper (UZ)**: fiscal virtual kassa + marking, Pro Bonus loyalty (Telegram bot / QR), Pro Alert (cash alerts to Telegram).
- **Paloma365** (from 134 700 UZS/month, offline-capable): kiosk, KDS + order-number board, combos, stop-list, station routing, cashback loyalty, aggregators, Telegram alerts.
- **Jowi** (Tashkent): portion costing, stock, bookings; Yandex Eats orders straight in (2023) with stop-list auto-reject.
- **Poster**: Multikassa fiscal add-on; Rahmat QR on pre-check (Payme/Click, 2%); QR menu; loyalty.
- Toast / Square: KDS + customer display is the standard pair.

## Uzbekistan specifics
- Wolt left UZ (March 2026). Yandex Eats (bought Express24 assets, ~87% share) has a POS API contract for eligible restaurants (rating 4.6+, 8+ outlets or 7+ orders/day/outlet). Uzum Tezkor: no public POS API found.
- Click/Payme QR payments must be bound to the OFD fiscal receipt.
- Catering MXIK groups: 10202001 main menu, 10202002 other services, 10202003 catering/banquets; combos 10202001002000000 ("fast-fud", "dona (to'plam)"). Wrong/old codes are flagged on the tax portal.
- June 2026: catering gets 40% VAT refund, voluntary 6% simplified VAT.

## Gaps, ranked (no partner needed first)
1. "Buyurtmangiz tayyor" board + customer display — building (cafe4-board)
2. Kitchen screen (KDS) on a tablet — building (cafe4-board)
3. Stop-list (+ auto-stop from recipes) — building (cafe4-stoplist)
4. Fixed-price combos — building (cafe4-combos)
5. Kitchen station routing — building (cafe4-stations)
6. Catering MXIK defaults + missing-code warning — building (cafe4-stoplist)
7. Loyalty / cashback by phone or Telegram — later
8. QR payment on pre-check bound to fiscal receipt — needs Click/Payme merchant agreement
9. Table QR menu / self-order — later, weak evidence of demand
10. Yandex Eats order intake — needs API contract and an eligible shop

## Not verified
Express24 merger close, Uzum Tezkor share, how a service charge must appear on a fiscal receipt, whether a combo is one receipt line or split, aggregator developer APIs, real usage of QR menus / order boards in UZ.

## Sources
- https://paloma365.com/en/fastfood , https://paloma365.com/en/uzbekistan
- https://www.spot.uz/oz/2023/05/10/yandex-eats-jowi/
- https://www.spot.uz/ru/2025/03/18/r-keeper/
- https://joinposter.com/en/applications/multikassa , https://joinposter.com/en/applications/rahmat
- https://yandex.com/promo/eats/uz/rest_faq_integration
- https://kun.uz/en/news/2026/02/25/wolt-announces-exit-from-uzbekistan-market
- https://buxgalter.uz/oz/publish/doc/text199575_umumiy_ovqatlanish_korhonasi_tuplamga_qaysi_mhikni_qullashi_lozim
- https://www.spot.uz/oz/2022/11/28/mxik/
- https://dev.fbox.uz/pages/api-reference/endpoint/payment/click/fiscalization
- https://kun.uz/en/news/2026/05/07/govt-to-simplify-vat-refunds-for-restaurants-allow-40-reimbursement-regardless-of-cashless-payments
