# Legal pages (/shartlar, /maxfiylik)
Source for the lawyer: `../docs/legal/*-draft.md` (never edited here). Public text: `src/legal/shartlar.ts`, `maxfiylik.ts` (same section order; notes/banner removed).
1. Edit the draft, then mirror the change in the matching `.ts` section (clause numbers stay as `N.M.` prefixes). `npx vitest run` fails if section headings drift.
2. Placeholders: `{{OPERATOR_NAME}}`, `{{INN}}`, `{{HUQUQIY_SHAKL}}` (by `legalForm`), `{{TELEFON_Q}}` etc. come from `OPERATOR`; every other `{{KEY}}` is a decision in `PARAMS` (`src/legal/operator.ts`).
3. Draft `{{KUN}}`/`{{SANA}}` map to named params (`QAYTARISH_KUN`, `EKSPORT_KUN`, `SOROV_KUN`...) or `LEGAL_VERSION`; `{{TEKSHIRING}}`, `{{SLA}}` and the "Oxirgi tekshiruv sanasi" line were dropped on purpose.
4. To publish: lawyer approves -> fill `OPERATOR` (name, inn, address, email) and all `PARAMS` -> set `LEGAL_VERSION` to `YYYY-MM-DD` (no `-draft`) -> set `ready: true`.
5. `isPublishable()` also checks the fields, so `ready: true` with an empty field still shows the notice (noindex, not in sitemap).
6. While not ready both routes are still prerendered (calm notice, `noindex`); `sitemap.xml` (vite.config.ts `onFinished`) lists them only when ready.
7. /royxat shows the required consent checkbox only when ready; otherwise a neutral line with links.
8. After any wording change, bump `LEGAL_VERSION` (shown as "Oxirgi yangilanish").
