# Ops notes: per-shop backup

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

## Reference script

`baribiz-backup.sh` does `pg_dump` (custom format), copies `licenses.json`, `server_sync_data.json`, `updates/`, the built-in export directory and the env file, packs them with `tar` and encrypts with `age` to `BACKUP_AGE_RECIPIENT`, then keeps the newest `BACKUP_KEEP` archives. Needs `pg_dump`, `age`, `tar`. Run it as root (the env file is root-only) from cron or a systemd timer, and copy the result off the host. Adjust to match the live server before relying on it.

## Optional Telegram alerts (env)

| Variable | Default | Meaning |
|---|---|---|
| `HEARTBEAT_ALERTS` | off | `true` warns the owner about silent kassas and failed sync events. |
| `DAILY_DIGEST` | off | `true` sends the daily digest (low stock, dead stock) to the owner once a day. Needs the Telegram bot. |
| `DIGEST_HOUR` | `21` | Hour 0-23 in Asia/Tashkent (UTC+5 fallback) at which the digest is sent. Invalid values fall back to 21. |

The digest has no stored "last sent" marker: after a restart it waits for the next day's hour, so it is never sent twice, but it is skipped if the server is down exactly at that hour.

## Vendor alert engine (env)

PostgreSQL only, off unless `ALERTS_ENGINE=true`. Every few minutes the server evaluates fleet rules (code in
`backend/internal/alerts`), keeps the `alerts` table in sync (migration 022: open, refresh, resolve by fingerprint)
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
