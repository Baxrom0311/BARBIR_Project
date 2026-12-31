# Staging environment and metrics

## Staging

A staging copy runs the **same binary** as production against a **separate database** on a **separate
domain**. Every server change, migration and risky config goes there first (MASTER-PLAN phase 0). The
same host is the **restore/drill host** for backups (BACKUP-PITR.md section 7), so each monthly drill also proves
that staging can be rebuilt from production backups.

### Topology

| | Production | Staging |
|---|---|---|
| Host | current VM | a separate small VM (2 vCPU / 4 GB is enough), ideally in the **other** DC |
| API domain | current API domain | e.g. `staging-api.<your domain>` (placeholder), its own TLS certificate |
| Web panel origin | `https://baribiz.uz` | e.g. `https://staging.<your domain>` |
| systemd unit | `baribiz` | `baribiz-staging` (same unit file, other env file and data dir) |
| Env file | `/etc/baribiz.env` | `/etc/baribiz-staging.env` |
| Data dir | `/opt/baribiz/data` | `/opt/baribiz-staging/data` |
| PostgreSQL | main cluster, WAL-G → `pg-prod` | own cluster/database; **no** archiving into `pg-prod` (own prefix `pg-staging` or archiving off) |
| Private backup keys | **never** | yes (it restores and drills) |

Never point a real kassa or a shop owner's phone at staging. Use a test kassa or the dev POS build
(`dev-pos.bat`) with the staging URL.

### Env differences (staging vs production)

| Variable | Staging value | Why |
|---|---|---|
| `DATABASE_URL` | the staging database | separate data; never the production URL |
| `PUBLIC_BASE_URL` | `https://staging-api.<your domain>` | QR pairing and links must point at staging |
| `WEB_ALLOWED_ORIGINS` | the staging web origin | cookie auth is same-origin only |
| `SYNC_TOKEN`, `LICENSE_ADMIN_TOKEN`, `METRICS_TOKEN` | new random values | a leaked staging secret must not open production |
| `LICENSE_SIGNING_KEY` | a **different** key | staging licenses and shop tokens must not be valid on production (and the other way round) |
| `LICENSE_STORE_PATH` | under `/opt/baribiz-staging/data` | separate license registry |
| `TELEGRAM_BOT_TOKEN` | empty, or a separate test bot | a refreshed copy of production must never message real owners |
| `TELEGRAM_OWNER_CHAT_ID` | empty or the team's test chat | same |
| `HEARTBEAT_ALERTS`, `DAILY_DIGEST` | `false` | no alerts from a copy |
| `DEEPSEEK_API_KEY` | empty or a separate low-limit key | cost and quota isolation |
| `TENANT_BACKUP_DIR` | empty | staging is not backed up |
| `UPDATES_DIR` | its own dir | test POS update manifests without affecting real kassas |
| `BACKUP_STATUS_DIR` | `/var/lib/baribiz/backup-status` | shows `restore_drill` from the drill on this host |
| `PORT` / `BIND_HOST` | e.g. `8081` / `127.0.0.1` | behind its own reverse proxy vhost |

Everything else (AI limits, `LEGACY_SHOP_TOKENS`, `LICENSE_ENFORCE_SYNC`) should **match production**, so
staging tests what production will do.

### Data

Choose one:

1. **Synthetic data** (default): empty database, the server applies its embedded migrations on start, and
   then you pair a test kassa and the demo data (`seed_demo.flag` on the dev POS).
2. **Copy of production** (before risky migrations): restore with [RESTORE-RUNBOOK.md](./RESTORE-RUNBOOK.md)
   procedure A, then point `DATABASE_URL` at it. It contains real customer data: the same access rules as
   production apply, no developer laptops, and drop it when done. **Never** run staging with a production
   `TELEGRAM_BOT_TOKEN`.

### Release flow

1. CI builds the binary (no local builds).
2. Deploy to staging: copy the binary, then `systemctl restart baribiz-staging`, then `curl -s localhost:8081/health`.
3. Smoke test: pair a test kassa, push a sale, open the web panel, run `/api/v1/reports/today`, and check
   `/metrics` (5xx count flat).
4. Migrations: run them on a fresh production copy (data option 2) when they touch big tables (`sync_log`,
   `sales`). Note how long they take.
5. Only then production, using the deploy routine with its backup step first.

### Smoke test script

`scripts/ops/staging_smoke.sh` runs the API side of the smoke test (and the RLS-ROLLOUT.md step 4 checklist) against
the running staging server, on the host itself:

```bash
ssh go-judge
cd /path/to/checkout   # or copy scripts/ops/staging_smoke.sh to the host
sudo bash -c 'set -a; . /etc/baribiz-staging.env; set +a; BASE=http://127.0.0.1:8081 bash scripts/ops/staging_smoke.sh'
```

It creates two throwaway trial shops (`smoke-<timestamp>-A/B`) through the public signup, pushes a product, a shift and
a sale for shop A as a kassa, and checks the phone endpoints, a second kassa's pull, the owner website API, the
public QR menu and a waiter call, device-code onboarding (approved through A's website session), vendor admin
`fleet` / `tenants`, `/metrics`, and that shop B (and the legacy `SYNC_TOKEN` shop) sees none of A's data, including
after B pushes events that reuse A's ids. Last it scans the `baribiz-staging` journal since the start of the run
for `42501` / row-level security / `shop_context_missing` errors and prints the server's `RLS:` start-up line.

- Output: one line per check, `PASS <name>`, `FAIL <name>: <reason>` or `SKIP <name>: <reason>`, then `SUMMARY`.
  Exit code 1 when any check failed. Tokens, passwords and cookies are never printed.
- It refuses to run unless `BASE` contains `:8081` (`SMOKE_ALLOW_ANY=1` overrides; never use it for production).
- Uses `LICENSE_ADMIN_TOKEN`, `METRICS_TOKEN`, `SYNC_TOKEN` and `WEB_ALLOWED_ORIGINS` from the env file; a missing
  admin or metrics token turns those checks into `SKIP`.
- Signup allows 5 per IP per hour and each run makes 2, so at most two runs per hour.
- The shops stay on staging (harmless; their ids are printed). `SMOKE_CLEANUP=1` asks the admin API to start their
  deletion; the purge itself is only possible after the 30-day window.
- Needs only bash, curl and python3 (standard library). `SMOKE_UNIT=none` skips the journal scan.

## Metrics

The server serves Prometheus metrics at `GET /metrics` (text format 0.0.4, no extra dependencies;
code in `backend/internal/metrics`).

### Access

- **`METRICS_TOKEN` set** (24+ characters): only `Authorization: Bearer <METRICS_TOKEN>` is accepted, from
  anywhere. A wrong or missing token gets 401. A token shorter than 24 characters keeps `/metrics` closed
  for everyone, and start-up logs it.
- **No token:** only a direct loopback request is served, meaning a `127.0.0.1`/`::1` peer, a `localhost`
  Host header and no forwarding headers. It is never served when `LICENSE_TRUST_PROXY=true`. Everyone
  else gets 404.
- Recommended: set a token **and** block `/metrics` in the public reverse proxy
  (`location = /metrics { return 404; }`). Prometheus scrapes `127.0.0.1:8080` directly or over a private
  network.

Prometheus scrape config:

```yaml
scrape_configs:
  - job_name: baribiz
    metrics_path: /metrics
    authorization:
      type: Bearer
      credentials_file: /etc/prometheus/baribiz-metrics-token   # contains METRICS_TOKEN
    static_configs:
      - targets: ['127.0.0.1:8080']
        labels: {env: prod}
```

### What is exported

| Metric | Type | Labels | Meaning |
|---|---|---|---|
| `baribiz_build_info` | gauge | `version` | always 1 |
| `baribiz_process_start_time_seconds` | gauge | | process start (restarts) |
| `baribiz_http_requests_total` | counter | `method`, `route`, `code` | requests; `route` is the registered pattern (`/api/v1/shifts/{id}`) or `unmatched`, never the raw path, so no ids or shop names appear |
| `baribiz_http_request_duration_seconds` | histogram | `method`, `route` | latency, buckets 5 ms … 10 s |
| `baribiz_sync_events_total` | counter | `outcome` = `accepted` / `rejected` / `failed` | events in `POST /api/v1/sync/push`; `failed` = the whole batch errored (500/503) |
| `baribiz_db_pool_{total,acquired,idle,max,constructing}_conns` | gauge | | pgx pool (PostgreSQL only) |
| `baribiz_db_pool_{acquire,empty_acquire,canceled_acquire}_total`, `baribiz_db_pool_acquire_duration_seconds_total` | counter | | pool waits (pressure) |
| `baribiz_pg_wal_archived_total`, `baribiz_pg_wal_archive_failed_total` | counter | | from `pg_stat_archiver` (continuous backup) |
| `baribiz_pg_wal_last_archived_timestamp_seconds`, `..._last_failed_timestamp_seconds` | gauge | | last WAL upload / failure; absent until the first one |
| `baribiz_backup_last_success_timestamp_seconds` | gauge | `kind` | read from `$BACKUP_STATUS_DIR/<kind>.last_success`: `daily` and `offsite` (baribiz-backup.sh), `basebackup` (WAL-G), `restore_drill` (drill host) |

`BACKUP_STATUS_DIR` defaults to `/var/lib/baribiz/backup-status`. Set it to `off` to disable this metric.
Each status file holds one Unix timestamp. A missing directory or file means no sample, so alert on
`absent()`.

### Alert rules (Prometheus, send to the vendor Telegram group via Alertmanager)

```yaml
groups:
  - name: baribiz
    rules:
      - alert: BaribizDown
        expr: up{job="baribiz"} == 0
        for: 5m
      - alert: Baribiz5xxHigh
        expr: sum(rate(baribiz_http_requests_total{code=~"5.."}[10m])) / sum(rate(baribiz_http_requests_total[10m])) > 0.02
        for: 10m
      - alert: BaribizSyncFailing
        expr: increase(baribiz_sync_events_total{outcome="failed"}[15m]) > 0
        for: 15m
      - alert: BaribizDbPoolSaturated
        expr: baribiz_db_pool_acquired_conns / baribiz_db_pool_max_conns > 0.9
        for: 10m
      - alert: BaribizWalArchiveFailing
        expr: increase(baribiz_pg_wal_archive_failed_total[15m]) > 0
        for: 15m
      - alert: BaribizWalArchiveStale        # archive_timeout is 300 s, so > 15 min means it stopped
        expr: time() - baribiz_pg_wal_last_archived_timestamp_seconds > 900 or absent(baribiz_pg_wal_last_archived_timestamp_seconds)
        for: 5m
      - alert: BaribizBaseBackupOld
        expr: time() - baribiz_backup_last_success_timestamp_seconds{kind="basebackup"} > 26*3600 or absent(baribiz_backup_last_success_timestamp_seconds{kind="basebackup"})
      - alert: BaribizDailyBackupOld
        expr: time() - baribiz_backup_last_success_timestamp_seconds{kind="daily"} > 26*3600
      - alert: BaribizOffsiteBackupOld
        expr: time() - baribiz_backup_last_success_timestamp_seconds{kind="offsite"} > 26*3600 or absent(baribiz_backup_last_success_timestamp_seconds{kind="offsite"})
```

On the staging/drill host, add `time() - baribiz_backup_last_success_timestamp_seconds{kind="restore_drill"} > 35*24*3600`
(the monthly drill did not pass). Disk usage (> 75 %) comes from node_exporter. It matters because a
failing `archive_command` makes `pg_wal` grow.

Without Prometheus yet: the systemd units already alert on failure through `baribiz-alert@` (Telegram),
and `curl -s -H "Authorization: Bearer $METRICS_TOKEN" localhost:8080/metrics | grep backup` gives a manual check.

### Automatic soak (installed 2026-12-31)

`baribiz-staging-smoke.timer` runs `/usr/local/bin/baribiz-staging-smoke.sh` (copy of `scripts/ops/staging_smoke.sh`)
every 3 hours with `SMOKE_CLEANUP=1` (units in `systemd/`). Results: `journalctl -u baribiz-staging-smoke --since -2d | grep -E "SUMMARY|FAIL"`.
First manual run 2026-12-31: pass=56 fail=0 skip=0 under `DB_RLS_FORCE=true`.
