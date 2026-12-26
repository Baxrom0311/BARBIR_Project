# AI receipt intake (chekdan kirim) — design

## Intent
A warehouse worker photographs a receipt or supplier waybill (nakladnoy) with the phone; the system reads it with an external
vision model and proposes a draft intake (kirim). The human reviews, fixes and approves. The AI never changes stock by itself.

## Goals
- Provider-agnostic "AI gateway" in the Go backend (adapters; first adapter: DeepSeek `deepseek-flash`, OpenAI-compatible
  `POST /chat/completions` with `image_url` base64). Other providers (Claude, Gemini, OpenAI) can be added without touching callers.
- One endpoint: `POST /api/v1/ai/receipt` -> structured draft + server-side validation + product matching suggestions.
- Phone UI (camera/gallery -> review/edit -> approve) that creates a normal stock intake through the existing intake path.
- Per-shop monthly quota and rate limit now; the quota/feature flag is shaped so dynamic tariffs plug in later.

## Non-goals (this round)
Own-server models, desktop/POS camera UI, creating brand-new products from a receipt line, analytics, tariffs/billing, the website.

## Anti-goals
Silent stock changes; trusting model arithmetic; storing receipt images or sending data to a provider without the shop's plan allowing it.

## Constraints and decisions (my calls)
- Stateless: the server does not store images or drafts; only a usage counter (shop, month, scans, tokens). No receipt content in logs.
- Validation in our code, never the model: qty x unit_price vs line total, sum(lines) - discount vs total, plausible dates, units; each line gets flags; the review UI highlights flagged lines in yellow.
- Weighed products: kg on the receipt becomes grams when the matched product `is_weighed` (existing intake rules).
- Matching: barcode first, then fuzzy name against the shop's products (normalized Latin/Cyrillic); suggestions with scores; unmatched lines must be matched manually or skipped in v1.
- Key and model via env: `AI_PROVIDER=deepseek`, `DEEPSEEK_API_KEY`, `AI_MODEL=deepseek-flash`, `AI_BASE_URL=https://api.deepseek.com`; no key -> 503 `ai_not_configured`.
- Privacy: provider data policy is not stated in DeepSeek's docs; the shop is told in the app that the photo is sent to an external AI service. The gateway keeps model choice swappable for that reason.

## Approaches considered
1. Gateway module with adapters in our backend (chosen): swap models, add fallback, quotas and cost control in one place.
2. Aggregator (OpenRouter) as the single API: quicker, adds a middleman fee; can still be one adapter behind (1).
3. Call the provider directly from the phone: leaks the API key, no quotas, rejected.

## Evidence so far
Synthetic receipts (clean, faded, Russian with discount, decimal kg, low-res, long list): 5 of 5 totals correct, 3-8 s, about 0.0005 USD each. Not representative of real photos; real-photo accuracy is unmeasured.

## Left to the builder
Exact prompt text and schema, fuzzy-matching details, image downscaling parameters, UI layout.
