# Open-source POS systems vs Bari Biz! (2026-12-28)

Which actively maintained open-source POS systems matter for a retail shop or a cafe / fast-food place, what they have that
Bari Biz! (v2-cafe) lacks, and what their licenses allow. Activity figures are from the GitHub API on 2026-12-28 (stars,
`pushed_at`, latest release or tag). Feature claims are taken from official READMEs and docs, linked in the Sources section.
A "?" means not verified. It does not mean "no".

Our baseline (v2-cafe, from `docs/research/2026-12-26-cafe-pos-market.md` and `docs/superpowers/specs/2026-12-2*-cafe-*.md`):
modifiers, fixed-price combos, recipes with stock deduction, tables and open orders (move to another table, void with
reason), waiter phone over local Wi-Fi, kitchen printer and stations, KDS and order-ready board on the kassa's Wi-Fi server,
stop-list (manual and auto from recipes), phone-number cashback, QR menu (read-only) plus per-table call-waiter /
request-bill, own-courier delivery, Telegram reports (`/kafe`, `/bugun`), kitchen prep times, catering MXIK helper, and
DataMatrix marking. The whole thing is a native offline-first Windows .exe with SQLite, an outbox and a Go server.

## 1. Overview

| Name | Stack | Offline | Fit | License (copying into closed product) | Activity (2026-12-28) |
|---|---|---|---|---|---|
| **Odoo POS + pos_restaurant, pos_self_order (Community)** | Python + PostgreSQL server, OWL/JS browser client | Partial: the browser keeps selling through short outages and syncs on reconnect. Odoo says it is not meant for long offline use. The backend needs the server. | Both (retail + restaurant). The KDS ("Preparation display") and Booking are **Enterprise only**. | **LGPL-3.0** (whole repo). You can't paste the code into closed source without LGPL obligations. Reading it for ideas is fine. | 56.7k stars, pushed today. Branches 18.0 / 19.0 / 20.0 plus saas-19.x |
| **ERPNext POS** | Frappe (Python, MariaDB), web | No. The built-in offline POS was removed after v12 (forum and 3rd-party sources). | Retail. The restaurant module is gone from core (see URY). | **GPL-3.0** | 42.6k stars, v16.64.1 (2026-12-24) |
| **POS Awesome V15** (ERPNext add-on) | Vue/Vuetify on Frappe | Yes: invoices, customers and payments offline, synced later | Retail (no tables or KOT in the README). Customer display, loyalty, scale barcodes. | **GPL-3.0** | 124 stars, 15.37.0 (2026-12-19). The original `yrestful/posawesome` is gone. |
| **URY** (restaurant on ERPNext) | Frappe/ERPNext + web apps (POS, KDS, self-order) | "Offline mode in POS" (README, details unverified) | Restaurant | **AGPL-3.0** | 449 stars, v3.0.0-beta.2 (2026-10-19). The KDS repo `ury-erp/mosaic` is no longer maintained and was merged into URY. |
| **OrderRestro** | NestJS + PostgreSQL/Prisma, Next.js, Socket.IO, Docker. Android app. | Yes: a local server runs billing, KDS and printing with no internet. The Android app sells offline. | Restaurant (closest to our feature set) | **AGPL-3.0**. A commercial license is offered. The name and logo are excluded. | 367 stars, v1.58.3 (2026-12-24), pushed today |
| **Floreant POS** | Java Swing desktop, embedded DB | Yes (standalone desktop) | Restaurant / fast food. Floor plan and delivery are paid plugins (ORO POS = PRO edition). | **MRPL 1.2** (MPL 1.1 + attribution). File-level copyleft: changed Floreant files stay open and attribution is required. | `floreantpos/floreantpos` 20 stars, tag v2.2.2-beta, commit 2026-12-02. Small but alive. |
| **uniCenta oPOS** | Java desktop, MySQL/Derby | Yes (desktop) | Both: switchable Retail / Restaurant screens, tables, kitchen printers + kitchen display monitors | **GPL-3.0** (SourceForge also lists LGPL/PD for parts) | SourceForge: community 5.0, last update 2025-08-10, ~494 downloads/week. The vendor site offers 5.4.0. Slow. |
| **Chromis POS** (uniCenta fork) | Java desktop | Yes | Both | GPL-3.0 (no license metadata on GitHub) | 24 stars, last commit 2025-08-01. **Effectively dormant, dropped.** |
| **Open Source Point of Sale (OSPOS)** | PHP CodeIgniter + MySQL, web | No (server web app) | Retail. "Restaurant tables" exists only as a basic feature. | **MIT + extra condition**: the footer copyright line must stay visible and unmodified | 4.6k stars, 3.4.4 (2026-12-16) |
| **NexoPOS** (+ Gastro module) | Laravel + Vue + Tailwind, web | Not stated (LAN client to a local server) | Retail core. Gastro (marketplace module, price unverified) adds tables, waiter/chef flow, kitchen screens, routing and modifiers. | **GPL-3.0** core. Gastro is a separate commercial module. | 1.3k stars, v6.3.0 (2026-10-22) |
| **Dolibarr TakePOS** | PHP ERP, web | No | Shops / bars / restaurants: floors and tables (drag and drop), QR auto-ordering, 2-line serial customer display. Bill split is a paid Dolistore add-on (EUR 50). | **GPL-3.0** | 8.0k stars, 24.0.4 (2026-11-25) |
| **TastyIgniter** | PHP Laravel, web | No | Restaurant **online ordering + table reservations**. Not an in-store POS. | **MIT** (copy freely, keep the notice) | 4.0k stars, v4.6.5 (2026-12-23) |
| **satisfecho/pos ("POS2")** | Angular + FastAPI + PostgreSQL | No (cloud / self-host) | Restaurant: tables, reservations, KDS, shifts | **AGPL-3.0** | 76 stars, pushed today |
| **POSR (ahmedali5530/restaurant-pos)** | React + SurrealDB | ? | Restaurant | **Not open source**: "POSR Source Available License". Don't copy. | 94 stars, 1.0.3 (2026-12-14) |
| **SambaPOS** | C# WPF | Yes | Restaurant | V3 was GPL-3.0, but **V3 is unsupported and the `emreeren/SambaPOS-3` repo is gone**. V4/V5 are closed. **Dropped.** | Dead (open part) |
| **Medusa / Saleor** | Node / Python headless commerce | No | E-commerce. Medusa has no in-store restaurant POS in core. | Medusa: MIT (except Enterprise files). Saleor: BSD-3. | Medusa 37.9k, v2.25.5 (2026-12-25). Saleor 23.7k. **Not relevant to us.** |
| Russian/CIS open source | Aldebaran (C++/Qt fast-food, Russian ECRs, SourceForge) and NORD POS (Openbravo fork) | — | — | — | Activity unclear or old. **No maintained open-source CIS cafe POS found.** iiko, R-Keeper, Paloma365, Jowi and Poster are all closed. |
| Standalone open-source KDS | BenClementt/OpenKDS (GPL-3.0, 12 stars, last push 2023), URY Mosaic (archived) | — | — | — | **No healthy standalone KDS.** The live KDS implementations sit inside Odoo EE, URY and OrderRestro. |

## 2. Feature matrix vs Bari Biz!

Y = yes, P = partial / paid add-on / Enterprise-only, N = no, ? = not verified.

| Feature | Bari Biz! | Odoo CE | URY | OrderRestro | Floreant | uniCenta | NexoPOS+Gastro | TakePOS |
|---|---|---|---|---|---|---|---|---|
| Native offline-first (no server needed to sell) | **Y** | P (short outages) | P | Y (local server) | Y | Y | ? | N |
| Modifiers | Y | Y (attributes) | Y | Y | Y | P | Y (Gastro) | ? |
| Combos | Y | Y (combo products) | ? | ? | ? | ? | ? | ? |
| Recipes, stock deduction | Y | P (mrp kits / pos_mrp) | Y (BOM) | Y (food cost) | ? | ? | ? | ? |
| Tables, open orders | Y | Y | Y | Y | Y (floor plan paid) | Y | Y | Y |
| Move order to another table | Y | Y | ? | Y | ? | Y | ? | ? |
| **Merge tables / bills** | **N** | Y | ? | Y | ? | ? | ? | ? |
| **Split bill (line / qty / guest)** | **N** (only split payment methods) | Y | ? | Y | Y | ? | ? | P (paid) |
| **Courses / fire course** | **N** | Y | Y | Y | ? | ? | ? | ? |
| Waiter phone on local Wi-Fi | Y | P (browser on LAN to server) | Y (mobile web) | Y | ? | N | Y | P |
| Kitchen printer + stations | Y | Y (order printers) | Y | Y | Y | Y | Y | P |
| KDS | Y | P (EE) | Y | Y | Y | Y | Y | ? |
| Order-ready board | Y | P (EE) | ? | ? | ? | ? | ? | ? |
| Stop-list (incl. auto from recipe) | Y | ? | P (stock check before order) | ? | ? | ? | ? | ? |
| Loyalty / bonus | Y | Y (pos_loyalty) | P (ERPNext loyalty) | Y (points, vouchers, memberships) | ? | ? | Y (rewards) | ? |
| QR menu | Y (read-only) | Y (self-order) | Y (self-order app) | Y | N | N | ? | Y |
| **QR ordering / pay from phone** | **N** | Y | Y | Y | N | N | ? | Y |
| Call waiter / request bill | Y | ? | ? | Y | N | N | ? | ? |
| Delivery + couriers | Y | P (UrbanPiper is not in CE) | P (order type) | Y (zones, fees, drivers, tracking link) | P (paid plugin) | ? | ? | ? |
| **Customer-facing display** | **N** | Y | ? | Y (with payment QR) | ? | ? | ? | Y (2-line) |
| **Tips** | **N** | Y | ? | ? | ? | ? | ? | ? |
| **Reservations** | **N** | P (EE Appointments) | N | Y (deposits, waitlist) | ? | ? | ? | ? |
| **Happy hour / time pricing** | **N** | P (pricelists, ?) | ? | Y | ? | ? | ? | ? |
| **Self-order kiosk** | **N** | Y (pos_self_order kiosk) | ? | Y | N | N | ? | N |
| Telegram reports | **Y** | N | N | N | N | N | N | N |
| Kitchen prep times / delays | Y | P (EE) | Y (delay, cancellation alerts) | Y | ? | ? | ? | ? |
| Uzbek fiscal / MXIK | **Y** | N | N | N | N | N | N | N |
| DataMatrix marking | **Y** | N (GS1 parsing only) | N | N | N | N | N | N |

None of them has Uzbek fiscalization, MXIK or Asl Belgisi marking. Only Floreant and uniCenta (old Java) are true desktop
offline-first apps. OrderRestro is the only one with a comparably broad cafe scope, built as a LAN server.

## 3. Ideas worth borrowing (ranked for Uzbek small cafes / fast food)

1. **Split bill by line / quantity / guest, plus move items between open bills** (Odoo, OrderRestro). Odoo: Actions >
   Split, pick products, then pay that sub-order or send it to a new order; repeat per guest. OrderRestro: by guest, line or
   quantity, several payment methods per bill. Groups paying separately ("har kim o'zinikini") is everyday in UZ cafes. We
   only split payment methods.
2. **Merge tables / bills** (Odoo "Transfer/Merge": pick an occupied table to merge into, an empty one to transfer). We
   already move orders; merge is the missing half.
3. **Owner alerts for suspicious kitchen and table events** (URY): KOT-not-started alerts, long table occupancy,
   *excessive KOT cancellations*, modification tracking. Fits our Telegram bot cheaply: "Stol 5: 3 ta taom oshxonaga
   yuborilgandan keyin bekor qilindi". This is anti-theft value owners pay for (R-Keeper sells Pro Alert).
4. **Time-based pricing / "biznes-lanch" hours** (OrderRestro happy hour under marketing, Odoo pricelists). A rule sets a
   price or discount for a product or category within a weekday/time window. Lunch combos at fixed hours are common in
   Tashkent.
5. **Customer-facing display** (POS Awesome, OrderRestro, TakePOS). A second screen shows the live cart, total and a
   payment QR, and chimes when payment arrives (OrderRestro, UPI). For us: our local HTTP server could serve a "mijoz
   ekrani" page to a cheap tablet, like the order board. It pairs with a future Click/Payme QR.
6. **Course firing / hold-and-fire** (Odoo, OrderRestro, URY). Odoo: add lines under Course 1, Course 2, ...; "Order"
   fires course 1 to the kitchen and later "Fire Course 2" from the table. Useful for salads/soup and then shashlik/plov in
   sit-down cafes. Less so for fast food.
7. **QR ordering from the table (pay at kassa)** (Odoo pos_self_order, OrderRestro with a live table code, URY self-order,
   TakePOS). Our QR menu is read-only. Adding "send order to kassa for confirmation" reuses the waiter POST path.
   OrderRestro protects it with a rotating table code, similar to our table ref.
8. **Tips (choy puli) recorded separately from revenue** (Odoo: Tip button at payment, its own payment method, not
   counted as sales). It keeps the Z-report net revenue clean and lets owners share tips per waiter.
9. **Waste / write-off log and reorder (par) levels for ingredients** (OrderRestro: waste, stock takes, purchase orders;
   Odoo Inventory reordering rules min/max). A cafe loses margin on spoiled meat and greens. Write-offs with a reason plus
   a "par" per ingredient would feed `/kam` and the purchase list.
10. **KDS all-day counts and recall** (common KDS pattern; OrderRestro, URY have multi-station KDS with prep tracking). A
    sidebar summing open quantities per dish ("Lavash: 7") helps a grill cook batch. We have "Qaytarish" (recall from
    ready) already.
11. **Reservations with deposit and waitlist** (OrderRestro, Odoo EE Booking with stages Booked / Checked-In / No Show,
    TastyIgniter online booking). Relevant for banquet-type cafes and to'y/osh events, less for fast food.
12. **Self-order kiosk** (Odoo pos_self_order kiosk mode, OrderRestro, iiko Get Kiosk). Big fast-food chains only. The
    hardware cost is high for small shops.
13. **Delivery zones with fee, minimum and ETA, plus a customer tracking link** (OrderRestro). This extends our courier flow.
    A tracking link could be a Telegram message.
14. **Click-and-collect / scheduled pickup orders online** (TastyIgniter, OrderRestro). Could ride on the QR menu domain
    (`pos.baribiz.uz/menu/<token>`), but demand in UZ is unproven (Telegram ordering bots dominate).

## 4. License caution (plain terms)

- **MIT / BSD-3** (TastyIgniter, Saleor, Medusa core): you may copy code into our closed product. Keep the copyright and
  license notice. **OSPOS is MIT plus a condition** that its footer credit stays visible, which is awkward for copying
  UI code. Medusa's Enterprise files are not MIT.
- **LGPL-3.0** (Odoo Community): copyleft at the library level. If we copied Odoo code into our .exe, that code (and
  anything derived from it) would have to stay LGPL with source offered and relinking allowed. In practice that's
  incompatible with pasting it into closed Rust/Go code, and Odoo is Python/JS anyway. Odoo Enterprise modules are
  proprietary: don't look at them for code.
- **GPL-3.0** (ERPNext, POS Awesome, NexoPOS core, Dolibarr, uniCenta, Chromis, old SambaPOS V3): copying any code makes
  the whole distributed program GPL. Our .exe is distributed to shops, so this would force us to open-source the kassa.
  **Do not copy.**
- **AGPL-3.0** (URY, OrderRestro, satisfecho/pos, URY Mosaic): GPL plus a network clause. Running modified code as a
  service (our Go server, QR menu pages) also triggers source disclosure. **Strictest: do not copy.** OrderRestro offers a
  commercial license if we ever needed its code.
- **MRPL 1.2** (Floreant): file-level copyleft (MPL 1.1 style) with an attribution clause. Modified Floreant files stay
  open, and Floreant attribution is required. Avoid.
- **Source-available** (POSR): not open source. Don't copy.
- **Safe everywhere:** reading docs and UIs and re-implementing *ideas and workflows* in our own code. Features, UX
  patterns and data-model concepts are not covered by copyright licenses. Don't transcribe code, SQL schemas line by line,
  or UI text from GPL/AGPL projects.

## Not verified
Gastro (NexoPOS) price and feature depth; Odoo CE happy-hour via time-limited pricelists; URY split bill / table transfer
and the depth of its offline mode; Floreant and uniCenta combos, loyalty and stop-list; OrderRestro combos, order board and
stop-list; whether Odoo CE's customer display works without the IoT box.

## Sources
- Odoo repo / license: https://github.com/odoo/odoo (LICENSE: LGPLv3). Community modules checked in `addons/` on 19.0
  (pos_restaurant, pos_self_order LGPL-3, pos_loyalty, pos_mrp present; pos_preparation_display, pos_restaurant_appointment absent)
- Odoo restaurant docs (split, transfer/merge, courses, tips, booking): https://www.odoo.com/documentation/19.0/applications/sales/point_of_sale/restaurant.html
- Odoo preparation display is Enterprise: https://www.odoo.com/forum/help-1/preparation-display-279244 , https://www.odoo.com/documentation/18.0/applications/sales/point_of_sale/preparation.html
- Odoo offline mode (short-term only): https://www.odoo.com/documentation/19.0/applications/general/offline_mode.html , https://www.odoo.com/forum/help-1/how-is-the-point-of-sale-offline-mode-working-218314
- ERPNext: https://github.com/frappe/erpnext ; offline POS removed: https://discuss.frappe.io/t/offline-pos-in-version-13/64964 , https://discuss.frappe.io/t/pos-offline-mode-erpnext-14-or-15/121783/2
- POS Awesome V15: https://github.com/defendicon/POS-Awesome-V15
- URY: https://github.com/ury-erp/ury ; Mosaic (archived note): https://github.com/ury-erp/mosaic
- OrderRestro: https://github.com/Raktim94/orderrestro
- Floreant: https://floreant.org/ , https://github.com/floreantpos/floreantpos (LICENSE header: MRPL 1.2)
- uniCenta oPOS: https://sourceforge.net/projects/unicentaopos/
- Chromis: https://github.com/ChromisPos/ChromisPOS
- OSPOS: https://github.com/opensourcepos/opensourcepos (LICENSE: MIT + footer condition)
- NexoPOS: https://github.com/Blair2004/NexoPOS ; Gastro reseller listing (unverified): https://digital.mv.unitheme.net/code/php-scripts/add-ons/gastro-restaurant-extension-for-nexopos
- Dolibarr TakePOS: https://wiki.dolibarr.org/index.php/Module_Point_of_sale_(TakePOS) , https://dolibarr.fr/presentation-point-of-sale-pos.php , split add-on https://dolistore.com/en/modules/2123-Multiple-Split-Sales--TakePOS-.html
- TastyIgniter: https://github.com/tastyigniter/TastyIgniter
- satisfecho/pos: https://github.com/satisfecho/pos
- POSR license: https://github.com/ahmedali5530/restaurant-pos (LICENSE: POSR Source Available License)
- SambaPOS V3 status: https://sambapos.com/sambapos-v3-download/ , https://forum.sambapos.com/t/sambapos-v4-source-code/9870 , https://openhub.net/p/sambapos
- Medusa: https://github.com/medusajs/medusa ; Saleor: https://github.com/saleor/saleor
- CIS: https://sourceforge.net/projects/aldebaran/ , https://sourceforge.net/p/nordpos
- OpenKDS: https://github.com/BenClementt/OpenKDS
