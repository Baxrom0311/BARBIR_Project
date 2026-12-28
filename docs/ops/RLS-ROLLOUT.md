# Row-Level Security rollout (migration 040)

Goal: PostgreSQL itself keeps shops apart, so a query that forgets `WHERE shop_id` cannot return or change
another shop's rows. Background: `docs/research/saas-architecture.md` (sections 2.2, 3.3-A, phase 2).

## What is in place after the deploy

- Every table with a `shop_id` column has the policy `shop_isolation`:
  `USING / WITH CHECK (app.rls_bypass = 'on' OR shop_id = app.shop_id)`, and RLS is ENABLEd. Tables added later get
  the policy at the next server start (`db.ApplyRLSMode`).
- The live role (`baribiz`, not a superuser, verified) owns the tables. An owner skips the policies unless the table
  is FORCEd, so **with `DB_RLS_FORCE` unset nothing changes**: the server runs `NO FORCE` at every start.
- Request path: the Store's pool wrapper sets `app.shop_id` with `set_config(..., true)` inside a short transaction
  for every call whose context carries a shop (only when `DB_RLS_CONTEXT=true`, `DB_RLS_FORCE=true`, or the database
  already enforces RLS on the role). The setting is transaction-local, so a pooled connection never carries it into
  the next request (and it is PgBouncer transaction-mode safe).
- Cross-shop paths set `app.rls_bypass = 'on'` explicitly: login / token / session lookups that find the shop,
  device onboarding codes, website sessions, signup, the public QR menu by token, janitors, vendor admin, tenant
  purge (`db.WithRLSBypass`), and the small platform pool used by tenant backup/export, the vendor alert engine,
  metrics and restore (`Store.Pool()`, every session sets the bypass).
- A call with neither a shop nor the bypass sees **no** shop rows once RLS is enforced (fail closed).
- CI job `backend-rls` migrates with FORCE and runs the isolation tests as a role that owns nothing
  (`db.PrepareAppRole`), proving the policies on their own keep shops apart.

## Rollout

Do every step on staging first (`docs/ops/STAGING.md`), watch it for at least a day, then repeat on production.

1. **Deploy** (defaults). Check the start-up log line `[db] RLS: N ta do'kon jadvali, rejim NO FORCE ...`. N should
   be the number of shop tables (about 40). If it says 0, the tables are owned by another role: stop and fix
   ownership first (`ALTER TABLE ... OWNER TO baribiz`), because policies were not created.
2. **Confirm the role** (once, psql as the app role):
   `SELECT rolsuper, rolbypassrls FROM pg_roles WHERE rolname = current_user;` must be `f, f`. A superuser or
   BYPASSRLS role is never subject to RLS whatever the flags (the server logs a warning).
3. **Context only**: set `DB_RLS_CONTEXT=true`, restart. Every shop-scoped call now runs as
   `BEGIN; set_config; statement; COMMIT`. Watch p95 latency of `/sync/push`, `/sync/pull`, `/dashboard/*` and the
   pool metrics (`baribiz_pg_pool_*`) for a day. Nothing is enforced yet, so this step cannot hide data.
4. **Force**: set `DB_RLS_FORCE=true` (the context switches on with it), restart. Log line:
   `rejim FORCE (DB_RLS_FORCE=true)`. Check right away:
   - a kassa pushes a sale and it appears in `/dashboard/today` on the phone;
   - the phone and the website show products, shifts, debts;
   - the public QR menu opens and a waiter call reaches the kassa;
   - login, signup, QR login, device-code onboarding work;
   - vendor admin `/api/v1/admin/fleet` and alerts show every shop;
   - the nightly tenant backup still writes every shop (`TENANT_BACKUP_DIR`).
   Watch the logs for `new row violates row-level security policy` (SQLSTATE 42501): a write path without a shop
   on its context. Reads of such a path return empty results instead, so also watch for owners reporting empty
   screens.
5. **Rollback** at any time: unset `DB_RLS_FORCE` (and `DB_RLS_CONTEXT`) and restart; the server runs `NO FORCE`.
   The policies can stay; they cost nothing while not enforced.

## Later (not done here)

- A separate non-owner `baribiz_app` login role for the API (`db.PrepareAppRole` creates one with the right
  grants) and `DB_PLATFORM_URL` pointing at a `BYPASSRLS` platform role, so that even FORCE is no longer needed.
  Migrations then run as the owner through a separate DSN.
- `EXPLAIN` / `pg_stat_statements` before/after on the hot queries (all indexes already start with `shop_id`, and
  the policy wraps `current_setting` in sub-selects so it is evaluated once per statement).

## Data lifecycle in the same migration

- Owner export (`POST /api/v1/web/shops/{shop_id}/export`) and tenant deletion after a 30-day window (admin API):
  see `docs/ops/README.md`, section "Row-Level Security and data lifecycle".
- `SYNC_LOG_RETENTION_DAYS` (default 0 = keep forever): archive to `EXPORT_DIR`, then delete, never above the
  lowest kassa pull cursor. Keep it off until desktop kassas bootstrap from `/restore/snapshot` instead of a
  sync_log replay from cursor 0.
