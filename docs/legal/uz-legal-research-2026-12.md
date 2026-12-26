# Uzbekistan legal research for BARIBIZ SaaS (baribiz.uz) - as of 2026-12-19

NOT LEGAL ADVICE. Prepared for a lawyer to confirm. Method note: lex.uz pages were read through an automated page-summarizer (WebFetch), not by a human reading the original line by line. "VERIFIED-ON-LEX.UZ" below means the article/amendment note was seen on the lex.uz page via that tool. Article texts were paraphrased by the tool (quote limits), so exact wording must still be checked by a lawyer. Anything taken only from news sites is marked UNVERIFIED (news).

Status tags: **[V]** = VERIFIED-ON-LEX.UZ (URL given); **[U]** = UNVERIFIED.

---------------------------------------------------------------------------

## HEADLINE: the localization verdict (this changed in March 2026)

The old, strict rule (Article 27-1, in force since January 2021: all personal data of Uzbek citizens must be collected/stored on technical means physically in Uzbekistan) **no longer applies in that form**.

- [V] Law "On Personal Data" ZRU-547 (02.07.2019, in force 01.10.2019), https://lex.uz/ru/docs/4396428. Amendment notes on the page: **Law ZRU-1125 of 26.03.2026** amended Art. 3 (part 2), Art. 20 (part 1) and **Art. 27-1**. Article 27-1 text as seen now (four parts):
  1. Personal data of Uzbek citizens must be stored in compliance with the law's basic principles.
  2. Only these categories are subject to **mandatory storage in Uzbekistan**: (a) biometric data, (b) genetic data, (c) data of users of telecom operators operating in Uzbekistan.
  3. All other personal data MAY be stored and processed abroad if ONE of three conditions is met: (i) the foreign state is recognised as ensuring adequate (equivalent) protection; (ii) the operator adopts and follows standard contractual terms or binding corporate rules approved by the authorized body; (iii) the operator follows international data-management/storage standards from a list approved by the authorized body.
  4. The Cabinet of Ministers sets the list of countries with adequate protection.
- [U, news] Entry into force 27.03.2026 (kun.uz, spot.uz); no transitional period mentioned: https://kun.uz/ru/news/2026/03/28/xraneniye-nekotoryx-personalnyx-dannyx-za-predelami-uzbekistana-razresheno
- [V] **Cabinet of Ministers Resolution No. 415 of 29.07.2026 (in force 03.08.2026)**, "On approval of the list of foreign states ensuring equal protection of personal data", https://lex.uz/docs/8369688 . 49 states/territories. **Germany is on it (No. 10)**; also Netherlands, Ireland, Finland, France, UK, Japan, Russia, etc. **The United States is listed only for companies participating in the EU-US Data Privacy Framework.** **Mainland China is NOT listed** (only Hong Kong SAR).

### Verdict for our setup

| Component | Data | Verdict |
|---|---|---|
| Oracle Cloud Frankfurt (PostgreSQL) | Shop owner name/phone/password hash, shop customers' names/phones (debt ledger), device info, IPs | **Lawful under Art. 27-1(3)(i): Germany is on the adequacy list.** We do not hold biometric, genetic or telecom-user data, so mandatory localization does not apply. LOW risk. Note: for ~Jan 2021 - Mar 2026 the earlier rule would have made this non-compliant; that period is closed but a regulator could in theory look back [U]. Not a registry-trigger either (see Art. 20 below). |
| Cloudflare proxy | All HTTPS traffic passes through Cloudflare (mostly US company, edge nodes worldwide, incl. TLS termination) | **Grey zone, LOW-MEDIUM.** US is adequate only for DPF-certified companies (Res. 415). Whether Cloudflare is DPF-certified must be checked on dataprivacyframework.gov [U]. Edge processing happens in many countries, not only the US [U whether the law cares]. Practical: keep Cloudflare, disclose it, check DPF status, do not use "Keyless/regional" features unless needed. |
| DeepSeek (China) receipt-photo OCR | Supplier receipt photos (mostly company data; may contain cashier names, rarely personal data) | **Weakest point. MEDIUM.** China is not on the list, so 27-1(3)(ii) or (iii) is needed (approved standard clauses/BCR or listed international standard), OR the Art. 15 route (subject consent / other listed grounds). As of this research the approved standard clauses / standards list is [U, not found]; likely not yet practically available. Mitigations: (a) tell users not to photograph documents that show private individuals' data; (b) crop/blur is not possible reliably, so (c) get explicit user consent in the UI before each upload (Art. 15 consent route) and disclose in the policy; (d) the cheap fix: switch the OCR provider to one in an adequate jurisdiction (EU/UK/Japan region endpoint, or US DPF-certified vendor) or run an open OCR model on our Frankfurt server. Also note data is "not stored by us" but is still transferred. Also see AI-liability item below. |
| Telegram bot | Report text sent to the owner's Telegram; may include customer names/debts | Telegram is not clearly in any adequate jurisdiction [U]. Cheapest fix: **do not put customer names/phone numbers in bot messages** (amounts and counts only); make sending customer-level data opt-in with consent. |
| Hosting in Uzbekistan | - | **Not legally required** for our data categories. Optional later (marketing: "data in Uzbekistan"). Providers to ask if wanted: Uztelecom, UzCloud, IT Park-linked data centres, Beeline/Ucell clouds [U: no prices/availability checked]. Moving costs more than Oracle free tier, so only do it if a customer (bank, state body) requires it. |

**Be blunt:** if a lawyer or regulator reads Art. 27-1 differently from the lex.uz text above, or if the news reports of 27.03.2026 were the whole picture and the lex.uz edition is later superseded, the old localization rule could return. Re-check the lex.uz edition date before launch of paid plans.

---------------------------------------------------------------------------

## Q1. Law "On Personal Data" (ZRU-547) - details

Source for all [V] items: https://lex.uz/ru/docs/4396428 (law as amended; latest listed amendment notes: ZRU-1125 of 26.03.2026; constitutional law ZRU-1158 of 13.07.2026 (Art. 3, new part 3, from 25.07.2026); ZRU-1174 of 11.09.2026 (Art. 25 part 3 para. 14); ZRU-880 of 28.11.2023 (Art. 34); earlier edition 15.01.2021 (ZRU-666)).

1. **Definitions - Art. 4 [V]**: personal data = information on any medium relating to or allowing identification of a specific individual; also defined: subject, personal database, processing, **owner (egasi)**, **operator**, third party. Participants - Art. 9 [V].
2. **Scope - Art. 3 [V]**: the law does not apply to an individual processing data for personal/household needs, nor to state-secret, intelligence and AML data; since 2026 defence/national-security information is excluded.
3. **Legal bases - Art. 18 [V]**: processing requires a listed ground, incl. subject's consent, performance of a contract, legal obligation, legitimate interests (as paraphrased), anonymised research, publicly available sources. Purpose limitation and accuracy - Art. 19 [V]; use limited to stated purposes - Art. 12 [V]; destruction when purpose reached or consent withdrawn - Art. 17 [V].
4. **Consent - Art. 21 [V]**: given "in any form that allows confirming that it was obtained"; written form (incl. electronic document) required for special categories. A click-through checkbox with timestamp + stored policy version fits the "any form that allows confirmation" language [U on whether a regulator accepts checkbox for non-special data; lawyer to confirm]. Special data (Art. 25: origin, beliefs, union membership, health, private life, criminal record) - prohibited unless an exception such as written consent applies [V]. Biometric/genetic - Art. 26 [V]. We collect none of these. Debt ledger entries could in principle reveal "private life" but not special categories [U].
5. **Notification of subject - Art. 23 [V]**: subjects must be notified in writing of purposes and rights when their data enters a database; operator must notify the subject within 3 days when data is passed to a third party (exceptions exist). **Practical consequence:** the shop owner (not we) collects customer data, so the shop owner is the one who must tell its customers; our terms must put this duty on the shop (and give a template sentence). [U whether the exceptions cover a trivial debt ledger.]
6. **Who are we, who is the shop?** The law has no GDPR-style "controller/processor"; it has *owner* (egasi), *operator* and *third party* (Art. 4 [V]). The shop owner decides purposes and means for its customers' data = owner/operator; we process on its behalf as operator/third party under its instruction. For the shop owner's own account data (name, phone, password hash, device, IP) we are owner+operator. [U: the exact legal characterisation of a cloud processor is not spelled out in what we read; lawyer to confirm.]
7. **Subject rights [partly V]**: update/correct within 3 days of request (Art. 11 [V]); refuse to provide data (Art. 13 [V]); withdraw consent / destruction (Arts. 17, 21 [V]); refuse purely automated decisions with legal effect, objection answered in writing within 10 days (Art. 24 [V]); notice of change/destruction/restriction (Art. 31 [V per summary]). Full rights article (access/info on request) not separately read [U].
8. **Security - Art. 27 [V]**: operators/third parties must take legal, organizational and technical measures to ensure confidentiality, integrity and prevent unlawful processing.
9. **Breach notification**: the lex.uz page has **no general breach-notification article** [V: none found on the page]. Cabinet Res. 415 as reported by yuz.uz/spot.uz sets: if a leak is found during **cross-border transfer**, notify the authorized body within **24 h**, causes/remedies within **72 h** [U, news-reported; text of Res. 415 body not read]. Treat 24h/72h as our internal standard anyway.
10. **Cross-border transfer - Art. 15 [V]**: allowed to adequate countries; to others with subject's consent, or to protect constitutional order/rights/health/morals, or under an international treaty; state may ban/restrict on defence/security grounds. Per press (U), for listed countries transfer needs no permit/notification of the authorized body (Res. 415).
11. **State Register - Art. 20 as amended 26.03.2026 [V]**: registration (notification principle) is required for databases that must be stored in Uzbekistan under Art. 27-1 (i.e. biometric/genetic/telecom-user data). Exemptions list incl. data processed without automated means, labour data, name-only databases, public data. Changes must be reported within 10 calendar days. **Our databases are outside the localised categories, so registration appears NOT required** [U: lawyer to confirm; before 2026 the rule was broader]. Fees/time: not found [U]. Authorized body: reported as the State Personalization Center under the Cabinet of Ministers (yuz.uz) [U; I found no evidence of a separate "Personal Data Agency" being created - searches returned nothing].
12. **Penalties - Art. 33 [V]**: liability "in the established order", refers to the Administrative Code and Criminal Code. Reported fines: Admin Code Art. 46-2 raised in 2022 to up to 7 BRV (citizens) / 50 BRV (officials) [U, news]. **New: Law O'RQ-1115 of 21.01.2026**: unlawful processing of personal data using artificial intelligence, incl. dissemination, fine 50-100 BRV + confiscation (https://gov.uz/en/digital/news/view/122739) [U on exact Code article; the gov.uz news page is not lex.uz]. This is relevant to our AI receipt feature: keep it user-initiated, limited, disclosed.
13. **Related**: Law on Informatization amended to add AI principles (via O'RQ-1115) [U].

---------------------------------------------------------------------------

## Q2. Public offer, e-contract, e-commerce, consumers

**Civil Code (Part 1, https://lex.uz/uz/docs/-111189, headings seen)** [V headings only; bodies NOT read]: Art. 367 Oferta; Art. 368 Ofertaning chaqirib olinmasligi; Art. 369 "Ofertaga taklif etish. Ommaviy oferta"; Art. 370 Aksept; Art. 358 Ommaviy shartnoma; Art. 360 Qo'shilish shartnomasi (adhesion contract); Art. 382 and 384 on changing/terminating contracts. Bank public offers cite Arts. 367, 369, 370 (incl. 370 part 4 for acceptance by conduct, e.g. payment) [U, secondary]. Art. 106 [V]: transaction may be concluded by conduct clearly showing intent. Art. 107 [V]: written-form deals may be concluded by exchanging documents. Lawyer must read bodies of 358, 360, 367-370, 382-384.

**Law "On Electronic Commerce" ZRU-792 of 29.09.2022**, https://lex.uz/ru/docs/6213428 [V; last 20k chars of text not read]. Amended by ZRU-1057 (17.04.2025, regulator = National Agency for Prospective Projects), ZRU-1158 (13.07.2026), and **ZRU-1173 of 10.09.2026, in force 12.12.2026** (amends Arts. 3,4,5,7,8,9,11,12,13,16,23,24; adds 10-1, 13-1, 13-2, 27-1). This is 7 days old: **re-read the edition fully.**
- Art. 11 [V]: "digital products" include access/subscription services **including cloud services**. So our SaaS falls under this law.
- Art. 14 [V]: electronic confirmation (SMS, Face-ID etc.) equals signature if it identifies/authenticates. Art. 15 [V]: acceptance = electronic document, message, or **performing the actions required by the offer**. Art. 19 [V]: contract concluded when offeror receives acceptance.
- **Art. 16 [V]: the offer must state the offeror's name, postal address, e-mail and phone**; licence details where required; procedure of contract, acceptance/withdrawal, how terms are changed, delivery and payment, prices, **return procedure and refunds** (the refunds item added 2026).
- Art. 12 [V]: operators (platforms) disclose full name, legal form, licences, services, conditions, prices/tariffs. Whether we are a "seller" or an "operator" is unclear; as a vendor of our own digital product we are most likely a seller [U]. Sellers = legal entities, sole proprietors, and self-employed persons on a platform (Art. 8 per tool) - **an unregistered private individual is not a recognised seller.**
- **Art. 21 [V]: contract terms must be clear and in the state language** (other languages may be added).
- Art. 20 [V]: for digital products, receipts, invoices and system messages are proof; own logs usable.
- Art. 22-23 [V]: payment by bank transfer/cards/payment systems/e-money; **for business buyers an electronic invoice and a virtual cash register reporting online to the tax authority are required** (this is the fiscalization duty of the seller of the SaaS, i.e. us, not the shop's POS). **Art. 23 part 4 (added 2026): e-commerce payments must go through separate bank accounts; sole proprietors/self-employed may also use e-wallets** [V, tool-paraphrase; lawyer to confirm in-force date 12.12.2026].
- TIN is not listed as mandatory on the site in what we read [V negative; but Art. 16 and tax practice make it advisable]. 
- Subscription auto-renewal: **no specific rule found** [U]. Use: explicit consent at sign-up, reminder before renewal, one-click cancel; plan to avoid auto-renewal until the lawyer confirms.
- Invoicing: B2B buyers need e-invoice (Art. 23). Free tier today means no invoices yet.

**Consumer protection law** No. 221-I of 26.04.1996 (edition 17.10.2025 per search; https://lex.uz/docs/14643) [V existence; article on consumer definition NOT read]. Applies to individuals buying for personal needs [U]. Our customers are shops (business) so B2B; but a sole-proprietor shopkeeper might claim consumer status [U]. Draft treats B2B but follows consumer-style fairness (clear terms, no one-sided clauses).

---------------------------------------------------------------------------

## Q3. Software/SaaS, legal form, taxes, payments (short and practical) - mostly UNVERIFIED

- **Cannot charge as a private individual.** E-commerce sellers = legal entities, sole proprietors, self-employed (Law ZRU-792 art. 8) [V]. Options: (1) *yakka tartibdagi tadbirkor* (YaTT / IP) - fastest; (2) *o'zini o'zi band qilgan* (self-employed) - check whether IT/software services and B2B invoicing to legal entities are allowed and the income cap [U]; (3) LLC (MChJ) - needed for larger customers, a separate bank account, or IT Park.
- Taxes for each (turnover tax vs VAT thresholds, social tax) [U - not verified on soliq.uz; do not rely]. Digital-services VAT/turnover regimes change often.
- **IT Park residency**: Presidential Resolution PP-388 of 26.12.2025, new rules from 01.04.2026; benefits tied to export revenue share; payment organisations excluded; simplified rule for SaaS to pay by public offer without E-contract registration (per it-park.uz news) [U, not lex.uz]. Probably not worth it before real revenue.
- **Payments**: use only licensed payment organizations/operators (Payme, Click, Uzum etc.) [U: check CBU licence register at cbu.uz]. Never touch card data ourselves. Money goes to the owner's business bank account (separate account for e-commerce payments, see Art. 23 pt 4).
- **Before accepting paid subscriptions** the owner must: register as YaTT/LLC; open a (separate) bank account; get tax regime + virtual cash register/e-invoice set up; contract with a licensed payment provider; publish the offer with Art. 16 data (name, address, email, phone, refund policy); decide data/hosting position; get a lawyer sign-off.
- **Fiscal**: Our POS does not yet fiscalize the shop's receipts; see separate memory note on fiscal research (registry requirement, E-POS delisted). Terms say so honestly.

---------------------------------------------------------------------------

## Q4. Advertising and language

**Law "On Advertising" ZRU-776 of 07.06.2022** (in force 09.09.2022, replaced the 1998 law), https://lex.uz/acts/6052633 [V]. Amended by ZRU-908 (2024), ZRU-963 (09.2024), ZRU-991 (11.2024), ZRU-1046 (03.2025), ZRU-1187 (listed 10.11.2026) [V per page notes].
- **Art. 6 [V]: advertising must be in the state language; translations allowed** (smaller font; outdoor ad translation max 40% of area). Art. 31 applies general rules to internet ads.
- Art. 2(9) [V]: information on a producer's/seller's own website that merely informs about assortment, usage rules or characteristics is excluded from "advertising"; promotional copy may still be advertising (Art. 5).
- Art. 5/16 [V]: false/misleading advertising prohibited (inaccuracy, exaggeration, omission); comparisons need factual evidence; advertiser provides documentary proof within 7 days of request (Art. 14), keeps records 3 years (Art. 15); fine 70 BRV for improper advertising (Art. 47) [V per tool].
- **"Tez orada" (coming soon)**: no express rule on unfinished products [V negative]. Judged under false-advertising rules. Safe practice: say "rejalashtirilgan" (planned), no dates, no "garantiya", no unprovable superlatives ("eng yaxshi", "100% xavfsiz"), no claims of fiscalization/Soliq integration until real.
- **Website language**: contract terms must be in the state language (e-commerce Art. 21); ads in the state language. Keep Uzbek (Latin) as the authoritative text; Russian/English only as translations. Note: Uzbek Latin/Cyrillic - Latin is the standard; fine.

---------------------------------------------------------------------------

## ACTION LIST (most urgent first)

1. **Before any paid plan or card payment:** register a legal form (YaTT or LLC), tax regime, separate bank account, licensed payment provider; no charging as a private individual. (Owner)
2. **Fix the DeepSeek transfer** (China not on Res. 415 list): either switch to an EU/UK/Japan-hosted or self-hosted OCR, or add explicit per-upload consent + warning ("do not photograph private individuals' data") and disclose it. Until fixed, keep the feature off by default. (Product)
3. **Publish the offer + privacy policy** (drafts in this folder) after lawyer review, with Art. 16 data: name, postal address, e-mail, phone, tariffs, refund procedure; state-language primary text; consent checkbox at registration with stored timestamp and version. (Product + owner)
4. **Telegram bot: remove customer names/phones from messages** (amounts/counts only), or gate behind explicit opt-in. (Product)
5. **Lawyer to confirm localization reading** (Art. 27-1 as amended 26.03.2026; Germany on list; no Art. 20 registration needed) and the status of Cloudflare DPF certification. (Owner/lawyer)
6. Put the data-collection duty on the shop: terms + in-app text telling shops to notify their customers (Art. 23). Add a template notice for the debt ledger. (Product)
7. Breach runbook: internal 24h/72h notice target; log retention; contact address monitored. (Owner)
8. Data-subject request process: respond within 3 days for corrections (Art. 11), 10 days for objections (Art. 24). Add export and delete-account functions (promised in terms). (Product)
9. Avoid auto-renewal until lawyer confirms; add reminder + cancel flow. (Product)
10. Landing copy: replace unprovable claims; label "Tez orada" items as planned, no dates. (Product)
11. Re-read the e-commerce law edition effective **12.12.2026** (ZRU-1173) in full. (Lawyer)

## UNVERIFIED POINTS FOR A LAWYER

1. Whether any transitional rule or implementing regulation modifies Art. 27-1 after ZRU-1125, and that the lex.uz edition read is current.
2. Whether Art. 20 State Register notification is truly not required for us; fees/procedure; the correct authorized body name (State Personalization Center vs a newer agency).
3. Approved standard contractual clauses/BCR and the list of international standards (27-1(3)(ii),(iii)): do they exist yet? Needed for China (DeepSeek) and non-listed countries; Art. 15 consent as fallback.
4. Cloudflare DPF certification and whether edge processing outside the listed countries is a "transfer" for the law; Telegram's status.
5. Owner/operator/third-party characterisation of a SaaS vendor vs the shop; contract requirements between them.
6. Breach notification: general duty and the 24h/72h rules (only press-reported for cross-border transfers).
7. Current administrative fines (Admin Code Art. 46-2 etc.) and the AI-processing liability (O'RQ-1115, 21.01.2026): exact articles, BRV amount.
8. Civil Code Arts. 358, 360, 367-370, 382-384 body texts; acceptance by conduct; unilateral change of adhesion terms; limits on liability clauses.
9. E-commerce law: status as seller vs operator; Art. 23 virtual cash register / e-invoice duties for SaaS; separate account rule effective date; subscription auto-renewal; any registry.
10. Consumer law applicability to sole-proprietor customers.
11. Self-employed vs YaTT vs LLC for software services; tax regimes; VAT threshold; IT Park benefits; payment-provider licences on cbu.uz.
12. Advertising: whether landing copy counts as advertising; no prior-approval needed.
13. Whether a checkbox is adequate consent form under Art. 21 and whether Art. 23 written notice can be electronic.
