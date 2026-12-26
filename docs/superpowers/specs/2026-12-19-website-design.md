# baribiz.uz website (landing -> accounts -> cabinet -> tariffs) — design

## Intent
Shop owners find Bari Biz! on baribiz.uz, create an account, manage their shops/devices and choose a plan, without talking to us.

## Phases
1. **Landing** (this round): static, fast, SEO-friendly, Uzbek, mobile-first, light/dark. Sections: hero, what it solves, real features, how it works, tariffs (names and what each includes; **no prices until the owner sets them**), FAQ, footer. CTAs point to /kirish and /royxat (pages land in phase 2).
2. **Auth pages + cabinet**: register/login with the existing account API (phone+password, many shops per account), cabinet showing shops, devices/sessions (revoke), license status. Web session via the same API (cookie or token held in memory; decided in phase 2 design).
3. **Tariffs + billing**: dynamic plans (admin-managed list of features and limits, `entitlements` already has the hook), payment provider (Payme/Click/Uzum: needs the owner's merchant account), phone OTP (SMS provider needed).

## Goals / non-goals / anti-goals
- Goals: honest, clear, fast (Lighthouse >= 90 mobile), accessible, brand-consistent (Emerald #10B981 + black, design/ folder).
- Non-goals now: pricing numbers, payments, cabinet, Russian text (i18n structure ready, Uzbek only first).
- Anti-goals: claiming features that do not exist yet. Real today: offline POS, warehouse, weighed goods, debt ledger, multiple kassas on one shop, phone app, Telegram reports, AI receipt intake (draft + human approval), device management. Mark as "Tez orada": product analytics/reports tier, AI profit and promotion advice, expiry-risk estimates, fiscal (tax) integration.

## Stack and hosting (my calls)
- `web/`: Vite + Vue 3 + TypeScript + Tailwind (the repo's planned stack), static prerender of the landing (vite-ssg or equivalent) so crawlers get real HTML; cabinet routes are client-only later.
- Served by Caddy from `/srv/baribiz-site` on the existing Oracle server at https://baribiz.uz (Cloudflare proxied, already live with a placeholder). API stays on https://pos.baribiz.uz.
- No third-party trackers or external fonts without need; images optimized; no fake testimonials, no invented customer logos or numbers.

## Left to the builder
Visual layout, copy polish (Uzbek, Latin), illustration/mockup approach (CSS/SVG based mock screens of the real UI are fine).

## Phase 2 decisions (accounts + cabinet) — my calls
- **Same origin**: Caddy proxies `https://baribiz.uz/api/*` to the Go backend (admin routes stay blocked), so the site needs no CORS and the session can be a cookie.
- **Web session** = account-level, opaque random token in an `HttpOnly; Secure; SameSite=Lax` cookie (`bz_web`), server stores only its hash (`web_sessions`), 7-day sliding expiry, revocable, listed in the cabinet later. Not a device token: web never receives shop sync tokens.
- **CSRF**: SameSite=Lax plus every state-changing web call requires `Content-Type: application/json` and a matching `Origin`; GETs are read-only.
- **Cabinet v1**: my shops (name, license/trial status and days left), devices per shop (list, revoke), add another shop, logout. "Tarif tanlash" is a visible disabled card until phase 3.
- **Known gap**: no SMS verification yet, so a phone number is not proven; anyone could register a number first. Mitigations now: rate limits, no sensitive data exposed before login; real fix = OTP provider in phase 3 (needs an SMS account).
