# Ops notes: per-shop backup

Related pages:

- [BACKUP-PITR.md](./BACKUP-PITR.md): continuous backup (WAL-G → S3, 14 days PITR + 12 monthly), setup, keys
- [RESTORE-RUNBOOK.md](./RESTORE-RUNBOOK.md): step-by-step restores (staging + row counts, new server, point in time, dump)
- [STAGING.md](./STAGING.md): staging environment, `/metrics` and alert rules
- `pitr/` (WAL-G wrapper, base backup, restore drill, row counts), `systemd/` (units and timers), `baribiz-alert.sh`, `backup.env.example`

A reference template of the server script is in [`baribiz-backup.sh`](./baribiz-backup.sh). It is a template written from the description below, not a copy of the live script, and it has not been run. It contains no secrets: the age public key, database URL and paths come from the environment. This page also describes what the Go server does by itself and what an external backup routine should expect.

## Built-in daily export (internal/tenantbackup)

PostgreSQL only. The job starts with the server and is off unless `TENANT_BACKUP_DIR` is set.

| Variable | Meaning | Default |
|---|---|---|
| `TENANT_BACKUP_DIR` | Directory for the exports. Empty disables the job. | empty (off) |
| `TENANT_BACKUP_AT` | Daily start time, `HH:MM`, server local time. | `03:40` |
| `TENANT_BACKUP_KEEP` | Files kept per shop (1..3650). | `14` |
| `TENANT_BACKUP_AGE_RECIPIENT` | Optional `age1...` public key. Files are then encrypted and get the `.age` suffix. Only the public key lives on the server. | empty (plain gzip) |
| `DATABASE_URL` | PostgreSQL connection string used by the server. | required |

An invalid `TENANT_BACKUP_AT`, `TENANT_BACKUP_KEEP` or recipient is reported at start-up.

Layout: `<TENANT_BACKUP_DIR>/<shop>/<YYYY-MM-DD>.ndjson.gz[.age]`. Shop ids that are not filename-safe are stored as `x-<hash>`. Directories are mode 0700, files 0600. Each file is written to a temp file and then renamed, and older files beyond `TENANT_BACKUP_KEEP` are removed.

Restore: `backend/cmd/tenantrestore`.

## What an external routine should do

1. Run `pg_dump` of the whole database daily (the export above is per shop and is not a full database backup).
2. Copy `TENANT_BACKUP_DIR` off the machine (another host or bucket), ideally encrypted with the same `age` public key.
3. Keep the private `age` key off the server.
4. Alert if the newest `*.ndjson.gz*` file is older than about 26 hours.
5. Test a restore into an empty database from time to time.

Other server state worth copying: `server.env` and the data directory (license store `licenses.json`, `server_sync_data.json` for single-shop mode, the `updates` directory).

## After restoring the database: rotate the data epoch

Kassas keep their synced outbox events for 30 days. They re-send them only when they see that the server's **data epoch** changed. The epoch is one row in `server_epoch` (migration 030), returned as `data_epoch` in `/health` and in every push reply, and as the `X-Data-Epoch` header. A restored database still has the old value, so rotate it by hand after **every** restore, before the server takes traffic again:

```sql
UPDATE server_epoch SET epoch = gen_random_uuid()::text, created_at = NOW();
```

Steps:

1. Stop the server so no kassa pushes into the half-restored database.
2. Restore the database (`pg_restore` of the full dump, or `tenantrestore` for a single shop).
3. Run the `UPDATE` above with `psql "$DATABASE_URL"`.
4. Start the server and check `curl -s https://<host>/health`: `data_epoch` must show the new value.
5. Watch the logs. Each kassa that comes online re-queues everything it synced in the last 30 days and pushes it again. The kassa shows the toast "Server tiklandi: N ta hodisa qayta yuborilmoqda". Push is idempotent (`ON CONFLICT DO NOTHING` on the event id), so events the backup already holds change nothing.

What this does not cover:

- Events older than 30 days that were missing from the backup. They are pruned on the kassa and cannot be re-sent.
- Phones. The mobile outbox has no epoch check yet. Phone events that went through a kassa's Wi-Fi server are re-sent by that kassa.
- The epoch is global. Rotating it after a single-shop `tenantrestore` makes every shop's kassas re-send 30 days of events. That is safe but means a burst of pushes (each shop is still limited to 120 pushes per minute).
- If a dump from before migration 030 is restored, the migration seeds a new random epoch on start. That has the same effect as rotating it.
- The single-shop JSON store (`DATABASE_URL` empty) has no epoch, so kassas never re-send after its file is restored.

## Reference script

`baribiz-backup.sh` does `pg_dump` (custom format), copies `licenses.json`, `server_sync_data.json`, `updates/`, the built-in export directory and the env file, packs them with `tar` and encrypts with `age` to `BACKUP_AGE_RECIPIENT`, then keeps the newest `BACKUP_KEEP` archives. It then uploads the archive to S3-compatible storage with `rclone` (`BACKUP_RCLONE_REMOTE`) or the aws cli (`BACKUP_S3_URI`, `BACKUP_S3_ENDPOINT`), checks the remote size, and prunes old remote copies (35 days + 12 monthly; `BACKUP_OFFSITE_PRUNE=false` leaves that to a bucket lifecycle rule). Settings go in `/etc/baribiz/backup.env` (see `backup.env.example`). Exit codes: 0 ok, 3 **offsite not configured**, 4 offsite upload/verify failed. Both 3 and 4 are failures on purpose, so the timer alerts. On success it writes `daily.last_success` / `offsite.last_success` to `BACKUP_STATUS_DIR` for `/metrics`. Needs `pg_dump`, `age`, `tar`, and `rclone` or `aws`. Run it as root (the env file is root-only) from `systemd/baribiz-backup.timer`. Adjust to match the live server before relying on it.

## Metrics env

| Variable | Default | Meaning |
|---|---|---|
| `METRICS_TOKEN` | empty | Bearer token for `GET /metrics` (24+ chars). Empty: loopback-only. Details in [STAGING.md](./STAGING.md#metrics). |
| `BACKUP_STATUS_DIR` | `/var/lib/baribiz/backup-status` | `<kind>.last_success` files of the backup scripts, exported as `baribiz_backup_last_success_timestamp_seconds`. `off` disables. |

## Optional Telegram alerts (env)

| Variable | Default | Meaning |
|---|---|---|
| `HEARTBEAT_ALERTS` | off | `true` warns the owner about silent kassas and failed sync events. |
| `DAILY_DIGEST` | off | `true` sends the daily digest (low stock, dead stock) to the owner once a day. Needs the Telegram bot. |
| `DIGEST_HOUR` | `21` | Hour 0-23 in Asia/Tashkent (UTC+5 fallback) at which the digest is sent. Invalid values fall back to 21. |

The digest has no stored "last sent" marker: after a restart it waits for the next day's hour, so it is never sent twice, but it is skipped if the server is down exactly at that hour.

## License registry in PostgreSQL (migration 029, opt-in)

Migration 029 adds the control tables `tenants`, `plans`, `licenses`, `license_devices` and `admin_audit_log`, and creates a `tenants` row for every shop id already present in the database. `licenses.json` (`LICENSE_STORE_PATH`) stays the source of truth for every license check: nothing reads the new license tables on the request path yet. Both switches below are off by default, so a deploy changes nothing until they are set. Both need `DATABASE_URL` and `LICENSE_SIGNING_KEY` (licensed shop ids are derived from it).

| Variable | Default | Meaning |
|---|---|---|
| `LICENSE_DB_IMPORT` | off | `true` copies the whole `licenses.json` into the control tables once at start-up. Idempotent: rows that did not change are left alone, nothing is deleted, the JSON file is only read. |
| `LICENSE_DB_MIRROR` | off | `true` writes every later registry change (new trial, activation, revoke, extend, release) to the control tables too, coalesced over about 2 seconds. A failed write is logged and retried after 30 seconds; it never affects the license answer. Changes in the last seconds before a shutdown can be missed, so enable `LICENSE_DB_IMPORT` together with it. |

One-off import from the command line (same code, exits afterwards; safe while the server runs). Use the server's normal environment: start-up checks such as `SYNC_TOKEN` still apply, and migrations run first.

```sh
DATABASE_URL=... LICENSE_SIGNING_KEY=... LICENSE_STORE_PATH=/path/licenses.json baribiz-server -import-licenses
```

What lands where: each license becomes a `licenses` row with id `lk_<sha256 prefix>`, `key_hash` (SHA-256 of the key) and `key_last4`; the raw key is never stored in PostgreSQL. Each trial becomes a `licenses` row with `kind = 'trial'` and id `tr_<trial id>`. Activations and trial device ids go to `license_devices`. Tenant status is a snapshot: license `active` -> `active`, revoked -> `suspended`, trial -> `trial`, blocked trial -> `suspended`; expiry is only in `licenses.expires_at`. A trial removed from the JSON (failed signup compensation) stays in PostgreSQL.

The seeded `plans` prices (bepul 0, dokon 149 000, biznes 249 000, tarmoq 199 000 per shop) are drafts and are not used anywhere yet.

`admin_audit_log` is append-only: triggers refuse `UPDATE`, `DELETE` and `TRUNCATE` (error code 42501). A database owner can still drop the triggers, so this protects against mistakes and the application, not against a superuser. Every import that changed rows adds one entry (`actor = system:license-import`).

## Vendor alert engine (env)

PostgreSQL only, off unless `ALERTS_ENGINE=true`. Every few minutes the server evaluates fleet rules (code in
`backend/internal/alerts`), keeps the `alerts` table in sync (migration 033: open, refresh, resolve by fingerprint)
and messages the **vendor** Telegram chat through the existing bot token. Shop owners never get these messages.
Messages carry the shop's business name, shop id, device id and counters only: no customer names, phones or
receipt contents.

| Variable | Default | Meaning |
|---|---|---|
| `ALERTS_ENGINE` | off | `true` starts the engine. The first check runs 15 minutes after start-up, so kassas can reconnect after a server outage before anything is judged silent. |
| `VENDOR_TELEGRAM_CHAT_ID` | empty | Vendor chat or group id (groups are negative). Empty: alerts are stored and visible in the admin API, nothing is sent. An unparsable value disables the engine with a start-up log line. Uses `TELEGRAM_BOT_TOKEN`; add the bot to the group first. |
| `ALERTS_INTERVAL_MIN` | `5` | Minutes between checks (1-60). |
| `ALERTS_SUMMARY_HOUR` | `9` | Hour (Asia/Tashkent) of the daily vendor summary: open alerts by severity, unacknowledged critical ones, silent shops, shops that appeared in the last 24 h. Same restart rule as the digest: never sent twice, skipped if the server is down at that hour. |
| `BACKUP_STAMP_FILE` | empty | File the external backup touches after each successful run (see `baribiz-backup.sh`). When set, `server_backup_stale` (critical) fires if it is missing or older than 26 h. |

Notification policy: a new alert is sent once; a critical one repeats every 6 h until it is acknowledged
(`POST /api/v1/admin/alerts/{id}/ack`) or resolves; a paged critical alert that resolves gets a short "HAL QILINDI"
line; warnings close silently; `printer_error` waits 30 minutes before its first message. Several alerts of one
check go out in as few messages as possible. If the database cannot be read three checks in a row, the engine
reports that directly (at most every 6 h). With several server instances only the holder of a PostgreSQL advisory
lock evaluates.

Rules (severity): `device_silent_4h` (warn, working hours 08-22 only), `device_silent_24h`, `device_silent_14d`
(critical; kassas silent over 60 days are no longer reported), `shop_silent_72h` (critical; shops whose trial or
license is expired/revoked are skipped by the silence rules), `sync_backlog` (warn: pending > 500, or oldest pending
> 2 h from telemetry), `sync_failed` (critical: failed outbox events), `sync_rejected_spike` (warn: >= 20 events
rejected by the server in an hour; counted in `sync_rejections`), `db_quick_check_failed` (critical),
`backup_stale` (warn: kassa backup > 48 h), `server_backup_stale` (critical), `sales_drop_day` (warn: yesterday <
40% of the same weekday's 4-week average, average >= 10), `usage_drop` (warn: last 7 days < 40% of the 4-week weekly
average, average >= 50), `trial_ending` (warn at 3 and 1 days left), `license_expiring` (warn at 7, 3, 1 days),
`crash_loop` (critical: >= 3 crash reports in an hour, or >= 10 in 24 h from telemetry). Waiting for other
migrations, and switched on automatically once their tables exist: `orphan_shop` (needs `tenants.shop_id`) and the
telemetry rules `printer_error`, `disk_low` (< 1 GB), `clock_skew` (> 5 min) plus the telemetry inputs of the
rules above (needs `device_telemetry`). A rule whose data is missing never resolves its open alerts.

Admin API (same `LICENSE_ADMIN_TOKEN` Bearer token as the license admin API; the license registry is not needed):
`GET /api/v1/admin/alerts?status=open|resolved|all&shop_id=&limit=`, `POST /api/v1/admin/alerts/{id}/ack`
(optional body `{"by": "name"}`), `GET /api/v1/admin/fleet`. See `/api/docs`.

## Row-Level Security and data lifecycle (migration 040, env)

Migration 040 puts the `shop_isolation` policy on every table with a `shop_id` column and ENABLEs RLS, but the
server's own (owning) role keeps bypassing it until `DB_RLS_FORCE=true`. The rollout steps are in
[RLS-ROLLOUT.md](./RLS-ROLLOUT.md). Nothing changes on deploy with the defaults below.

| Variable | Default | Meaning |
|---|---|---|
| `DB_RLS_CONTEXT` | off | `true`: every shop-scoped query runs in a short transaction that first sets `app.shop_id` (`set_config(..., true)`, transaction-local). Use it on staging/production first to measure the extra round trips before forcing. Switched on automatically when `DB_RLS_FORCE=true` or when the database already enforces RLS on the connecting role. |
| `DB_RLS_FORCE` | off | `true`: at every start the server runs `ALTER TABLE ... FORCE ROW LEVEL SECURITY` on all shop tables; otherwise `NO FORCE` (so flipping the flag back really turns enforcement off). Has no effect for a superuser or `BYPASSRLS` role (logged as a warning). |
| `DB_PLATFORM_URL` | `DATABASE_URL` | Optional separate DSN for the small cross-shop pool (tenant backup/export, vendor alerts, metrics, janitors). Its sessions always set `app.rls_bypass = 'on'`. |
| `EXPORT_DIR` | empty (off) | Export store: owner export ZIPs (`shops/<shop>/<id>.zip`, kept 7 days) and the sync_log archive (`sync_log_archive/<shop>/<first>-<last>.ndjson.gz`). Directories 0700, files 0600. Empty disables owner exports (503 `export_disabled`) and sync_log retention. Copy it off the machine like `TENANT_BACKUP_DIR`. |
| `EXPORT_SIGNING_KEY` | random per start | HMAC key for the 15-minute download links. Set it (32+ random characters) when several instances serve the API or links must survive a restart. Never commit it. |
| `SYNC_LOG_RETENTION_DAYS` | `0` (keep forever) | > 0 starts the janitor (every 6 h): sync_log rows older than this are written to `EXPORT_DIR` (gzip NDJSON, fsynced) and only then deleted, never above the lowest pull cursor of the shop's kassas (`devices.pull_cursor`, recorded by `/sync/pull`). Values below 30 are raised to 30. **Caution:** a brand-new desktop kassa still bootstraps by replaying sync_log from cursor 0, so with retention on it only receives the remaining history. Keep it at 0 until desktop bootstraps from `/restore/snapshot`. |

Owner export: `POST /api/v1/web/shops/{shop_id}/export` (website cookie) starts a job; `GET .../export/{id}` shows its
state and a signed `download_url`. The ZIP holds the full NDJSON export (restorable with `tenantrestore`), plus
`json/` and `csv/` per table.

Tenant deletion (admin token): `POST /api/v1/admin/tenants/{shop}/deletion` (status `churned`, 30-day window),
`DELETE` on the same path cancels, `POST /api/v1/admin/tenants/{shop}/purge` with `{"confirm":"<shop>"}` deletes every
row of the shop after the window (one transaction) plus its export files and sync_log archive, and leaves the
`tenants` row with `purged_at`. Every step is in `admin_audit_log`. Before purging, revoke the shop's licenses so
legacy `bz1` tokens cannot push data back; copies inside backups disappear with the backup retention.
