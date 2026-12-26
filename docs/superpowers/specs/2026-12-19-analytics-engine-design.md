# Product analytics engine ("Tahlil") — design

## Intent
The shop owner gets a smart analysis of product performance: what sells fast or slow, what is stagnating, what to reorder,
what to put on promotion, what price change could bring, and which stock is at risk of expiring. The key idea from the owner:
**every product has its own sell-through period (aylanish davri)**; judging all products by one fixed threshold is wrong.

## Goals
- Per-product metrics from real sales/intake history already on the server: velocity (units/day), days of cover, own reorder
  cycle, trend, weekday pattern, margin and profit contribution, ABC (value) and XYZ (demand variability) classes.
- Status RELATIVE to the product's own cycle: fast / normal / slow / stagnant / dead; "insufficient data" is a first-class result.
- Insights with evidence and confidence: reorder, dead stock, promotion candidates (long cover + healthy margin or expiry risk),
  price what-if (ranges, not promises), margin leaks, expiry-risk estimate (FIFO stock age vs shelf-life class, no manual dates).
- AI used where it is good: (1) classify product names into categories / shelf-life classes once and cache; (2) turn computed
  facts into short Uzbek explanations and action lists. AI never computes the numbers and never changes data.

## Non-goals now
Customer-level loyalty analytics, automatic price or stock changes, forecasting beyond ~4 weeks, own-server ML, UI (separate step).

## Anti-goals
Invented numbers (every number in an AI text must come from the provided facts; verified in code), false precision with little data,
treating a stock-out as zero demand, one global "dead stock = 30 days" rule.

## Method (my calls)
- Demand is measured only on days the product was available (stock-out bias removal using the stock timeline reconstructed from events).
- Own cycle = robust median of recent inter-sale gaps and, where present, intake intervals; thresholds scale with it.
- Cold start: fewer than N sale days -> "ma'lumot yetarli emas", no hard advice; category priors may be shown only as hints.
- Price what-if: elasticity estimated from the product's own price history when it has enough variation, else a wide category
  prior; result is a range with a confidence label and the assumptions listed.
- Weighed products use grams as base, kg for display (existing rules). Refunds are negative sales. Currency so'm, integers.
- Compute on demand with a short cache and a nightly refresh per shop; pure Go functions over time series (testable with synthetic data).
- Plan gating through the existing entitlements hook (`analytics_basic`, `analytics_ai`); defaults open until tariffs exist.
- AI text goes through the existing AI gateway (new text-completion method on the provider interface), same quotas/consent/privacy
  approach; shop sees only the narrative, we send aggregated facts, not raw receipts or customer data.

## Left to the builder
Exact thresholds, class names, SQL shapes, cache keys, prompt wording.
