# Continuous backup (PITR) to S3: design and setup

Requirement: every piece of database data must also live in cloud storage **away from the main server**,
so a dead server, a broken disk or a deleted VM loses at most a few minutes of data.

Nothing here has been run yet. These are templates written by reading the code and the tool docs. Do the
"First setup" steps below once, then run the restore drill (section 7) before relying on any of it.

## 1. Three layers

| Layer | What | How often | Where | Restores |
|---|---|---|---|---|
| **A. WAL-G (new)** | Physical base backup + every WAL segment (all committed transactions) | WAL: continuously, at least every 5 min (`archive_timeout = 300`). Base backup: daily 02:30 | S3 `.../pg-prod` | Whole cluster to **any moment** of the last 14 days, plus the 1st-of-month backups for 12 months |
| **B. Daily archive** (`baribiz-backup.sh`, extended) | `pg_dump` + `licenses.json`, `server_sync_data.json`, `updates/`, tenant export, server env, `tar` + `age` | daily 03:15 | local `/var/backups/baribiz` (14) **and S3 `.../daily`** (35 days + 12 monthly) | Whole database on any PostgreSQL version, plus the license file and other files that are not in the database |
| **C. Per-shop export** (`internal/tenantbackup`, unchanged) | NDJSON per shop | daily 03:40 | local `TENANT_BACKUP_DIR`, inside layer B | One shop (`cmd/tenantrestore`) |

Targets (MASTER-PLAN 4, 7.5): **RPO ≤ 5 min** (layer A; before this work it was up to 24 h), **RTO ≤ 4 h**
(measured by the drill), **monthly restore drill**.

The POS terminals keep `synced` outbox rows for 30 days, and push is idempotent. So events from the last
few minutes before a crash still exist on the kassas. There is no "re-push" command yet (MASTER-PLAN 8),
so for now that is a manual recovery path.

## 2. Why WAL-G (and not pgBackRest)

Both do physical backups, WAL archiving and PITR to S3. WAL-G fits this setup better:

- **Maintenance risk.** The research found claims that pgBackRest stopped being maintained in 2026
  (`saas-architecture.md` 2.5, risk table). They are not verified, but WAL-G is actively released and the
  architecture doc already picks it.
- **One static binary, configured from the environment.** There is no stanza, no repo host and no config
  file format to learn. The same `walg.env` works for `archive_command`, the daily backup and the restore,
  and the server already uses env files.
- **S3-compatible storage is a first-class target.** `AWS_ENDPOINT` + `AWS_S3_FORCE_PATH_STYLE` cover UzCloud,
  Servercore and other S3 providers.
- **Client-side encryption with only a public key on the server** (OpenPGP), the same idea as the `age`
  public key the daily archive already uses. A stolen server cannot read old backups.
- **Monthly copies** via `backup-mark` (permanent backups are skipped by `delete retain`), so
  "14 days + 12 monthly" needs no second repository.

pgBackRest's strengths (parallel verify, multi-repo, block-level incremental) matter for multi-TB
databases. The current database is small. If pgBackRest's status becomes clear and the database grows,
it can be revisited. Layer B is independent of this choice either way.

## 3. Bucket layout and access

```
s3://<bucket>/baribiz/pg-prod/   WAL-G (basebackups_005/, wal_005/)   key: walg (list/get/put/delete)
s3://<bucket>/baribiz/daily/     baribiz-YYYY-MM-DD_HHMMSS.tar.gz.age key: daily (put/list; delete optional)
```

- Put the bucket in **another data centre or region** than the server (for example a UzCloud S3 region
  that is not the server's, or Servercore uz-1b while the server is elsewhere). Same provider but a
  different DC is fine. The same disk or VM is not.
- Use **two keys** limited to their prefix when the provider supports it. The daily key can be write-only
  (no delete) with a bucket lifecycle rule doing the retention (`BACKUP_OFFSITE_PRUNE=false`). Then a
  compromised server cannot wipe the copies.
- Turn **bucket versioning** on if the provider has it, and object lock for `daily/` if available.
- Staging uses its own prefix (`.../pg-staging`) or no WAL archiving at all. It must never write into
  `pg-prod` (the drill forces `archive_mode = off` for this reason).

## 4. Keys (the owner MUST keep these off the server)

A backup is useless if the keys die with the server. Keep the following in a password manager **and** on
paper or a USB key in a safe. Without them nothing can be restored.

| Secret | Lives on production? | Needed to restore? |
|---|---|---|
| S3 endpoint, bucket, region, access key + secret (both keys) | yes (`/etc/baribiz/walg.env`, `/etc/baribiz/backup.env`) | yes |
| WAL-G OpenPGP **public** key | yes | no |
| WAL-G OpenPGP **private** key + passphrase | **no** (restore/staging host + offline copy) | yes |
| `age` **public** key (`BACKUP_AGE_RECIPIENT`) | yes | no |
| `age` **private** identity | **no** (restore host + offline copy) | yes, for layer B |
| `/etc/baribiz.env` (server secrets) | yes | inside every layer-B archive; also keep a copy |

Generate the WAL-G key pair on the owner's machine or the staging host, **not** on production:

```bash
gpg --quick-generate-key "BariBiz WAL-G backup" rsa4096 cert never
FPR=$(gpg --list-keys --with-colons "BariBiz WAL-G backup" | awk -F: '/^fpr/ {print $10; exit}')
gpg --quick-add-key "$FPR" rsa4096 encr never
gpg --armor --export "$FPR" > walg-backup-public.asc              # -> production
gpg --armor --export-secret-keys "$FPR" > walg-backup-private.asc # -> restore host + offline copy ONLY
```

RSA rather than curve25519, because WAL-G's OpenPGP code is old and RSA is its safest path.
**Check** during first setup that `wal-push` works on production with the public key only (step 5.6). If
your WAL-G build insists on a private key, switch both hosts to libsodium (`walg.env.example` shows how)
and keep that key offline the same way.

## 5. First setup on production

Prerequisites: PostgreSQL on Debian/Ubuntu (`/etc/postgresql/<major>/main`), root shell, `jq`, `curl`,
`rclone` (or `aws`), `age` (already used). The live server is **arm64**.

1. **Install WAL-G.** Download the latest v3.x release for PostgreSQL from
   <https://github.com/wal-g/wal-g/releases> (the `wal-g-pg-...-aarch64` asset for arm64, `...-amd64`
   otherwise) and verify its checksum. Then `install -m 0755 wal-g /usr/local/bin/wal-g` and check with
   `wal-g --version`. If there is no arm64 asset for your OS, build it on the staging host following the
   WAL-G README (`make pg_build`) and copy the binary over.
2. **Scripts:**
   ```bash
   install -m 0755 docs/ops/pitr/baribiz-walg          /usr/local/bin/baribiz-walg
   install -m 0755 docs/ops/pitr/baribiz-basebackup.sh /usr/local/bin/baribiz-basebackup.sh
   install -m 0755 docs/ops/pitr/baribiz-rowcounts.sh  /usr/local/bin/baribiz-rowcounts.sh
   install -m 0755 docs/ops/baribiz-backup.sh          /usr/local/bin/baribiz-backup.sh   # compare with the live one first
   install -m 0755 docs/ops/baribiz-alert.sh           /usr/local/bin/baribiz-alert.sh
   ```
3. **Config files** (fill in the placeholders, never commit them):
   ```bash
   install -d -m 0750 -o root -g postgres /etc/baribiz
   install -m 0640 -o root -g postgres docs/ops/pitr/walg.env.example /etc/baribiz/walg.env
   install -m 0644 walg-backup-public.asc /etc/baribiz/walg-backup-public.asc
   install -m 0600 docs/ops/backup.env.example /etc/baribiz/backup.env
   printf 'ALERT_TELEGRAM_BOT_TOKEN=CHANGE-ME\nALERT_TELEGRAM_CHAT_ID=CHANGE-ME\n' > /etc/baribiz/alert.env && chmod 0600 /etc/baribiz/alert.env
   ```
   `BARIBIZ_PGDATA` in `walg.env` must match `SHOW data_directory;`.
4. **Status directory for /metrics** (written by the scripts, read by the server):
   ```bash
   install -d -m 0775 -o root -g postgres /var/lib/baribiz/backup-status
   ```
5. **Storage check before touching PostgreSQL:**
   `sudo -u postgres baribiz-walg st ls` should list the (empty) prefix. Some older WAL-G builds lack
   `st`. Then try `sudo -u postgres baribiz-walg backup-list`, which should report "no backups found"
   without an error.
6. **Turn on WAL archiving:**
   ```bash
   cp docs/ops/pitr/postgresql-walg.conf /etc/postgresql/16/main/conf.d/baribiz-walg.conf
   systemctl restart postgresql        # short outage; kassas keep selling offline and re-push
   sudo -u postgres psql -c "SELECT pg_switch_wal();"
   sudo -u postgres psql -xc "SELECT * FROM pg_stat_archiver;"   # archived_count > 0, failed_count 0
   ```
   If `failed_count` grows, read `journalctl -u postgresql` and fix it now, because `pg_wal` keeps
   growing until archiving works. To back out, set `archive_mode = off` and restart.
7. **First base backup by hand:** `systemctl start baribiz-basebackup` (after step 8 has copied the unit),
   then `sudo -u postgres baribiz-walg backup-list --detail`.
8. **Timers:**
   ```bash
   cp docs/ops/systemd/baribiz-{backup,basebackup}.{service,timer} docs/ops/systemd/baribiz-alert@.service /etc/systemd/system/
   systemctl daemon-reload
   systemctl enable --now baribiz-basebackup.timer baribiz-backup.timer
   systemctl list-timers 'baribiz-*'
   ```
   If the live server runs `baribiz-backup.sh` from cron today, remove the cron line so it does not run twice.
9. **Daily archive offsite:** `systemctl start baribiz-backup && journalctl -u baribiz-backup -n 20`. You
   should see `backup ok` and then `offsite ok`. Exit code 3 means `backup.env` is missing or empty, 4 means
   the upload failed. Both mark the unit failed and send the Telegram alert.
10. **Metrics:** the server reads `/var/lib/baribiz/backup-status` by default (`BACKUP_STATUS_DIR`).
    `curl -s localhost:8080/metrics | grep -E 'backup|wal'` should show `basebackup`, `daily`, `offsite`
    and the `baribiz_pg_wal_*` lines. See [STAGING.md](./STAGING.md#metrics) for the alerts.
11. **Run the first restore drill** on the staging host (section 7). Until it passes, the backups are
    unproven.

## 6. Retention

- **WAL-G:** one full backup per day, `delete retain FULL 15` → at least 14 days of point-in-time recovery.
  On the first run of each month the new backup is marked permanent (`backup-mark`), so it and its WAL
  survive retention. Permanent backups older than 12 months are unmarked and then deleted by the next
  retention run. Change this with `BARIBIZ_RETAIN_FULL` and `BARIBIZ_MONTHLY_KEEP` in `walg.env`.
- **Daily archive:** 14 locally (`BACKUP_KEEP`). Remote: 35 days, plus the archive from the 1st of each
  month for 12 months (`BACKUP_OFFSITE_KEEP_DAYS`, `BACKUP_OFFSITE_KEEP_MONTHS`), or a bucket lifecycle
  rule with `BACKUP_OFFSITE_PRUNE=false`.
- Shop deletion (saas-architecture 3.3 E): deleted shop data disappears from backups only when these
  windows end (12 months for monthly copies). The privacy policy / offer must say so.

Rough size: one base backup ≈ compressed database size. WAL ≈ 288 forced segments a day when idle (well
compressed) plus real traffic. For a database of a few GB, expect tens of GB in the bucket.

## 7. Restore drill (monthly)

`docs/ops/pitr/baribiz-restore-drill.sh` runs on the **staging/restore host**. That host has the private
keys, `walg-restore.env` (a copy of `walg.env` with `WALG_PGP_KEY_PATH` pointing at the private key, plus
`WALG_PGP_KEY_PASSPHRASE`), PostgreSQL server packages of the **same major version**, `wal-g` and
`baribiz-rowcounts.sh`.

What it does:

1. Fetches the latest base backup into a scratch directory (`/var/tmp/baribiz-drill`).
2. Starts a scratch cluster with only a unix socket, port 5439, `archive_mode = off` and no preload
   libraries, then replays WAL from S3 to the end of the archive.
3. Prints the row count of every table.
4. Checks that `products`, `sales`, `sale_items`, `shifts` and `sync_log` exist, that `products` and
   `sync_log` have rows, and that the newest `sync_log.received_at` is younger than 48 h.
5. Prints how long the restore took (your measured RTO for the database part) and how old the newest event
   was (≈ RPO at drill time). Writes `restore_drill.last_success`, keeps the counts in `/var/lib/baribiz/drill/`,
   sends a Telegram line, and removes the scratch cluster.

Any failure exits non-zero, and `OnFailure=` sends an alert. `DRILL_MODE=dump` checks the daily archive
instead: download → `age -d` → `pg_restore` into a scratch database. Install:

```bash
install -m 0755 docs/ops/pitr/baribiz-restore-drill.sh /usr/local/bin/baribiz-restore-drill.sh
install -m 0755 docs/ops/pitr/baribiz-walg docs/ops/pitr/baribiz-rowcounts.sh /usr/local/bin/
install -m 0640 -o root -g postgres walg-restore.env /etc/baribiz/walg-restore.env
cp docs/ops/systemd/baribiz-restore-drill.{service,timer} docs/ops/systemd/baribiz-alert@.service /etc/systemd/system/
systemctl daemon-reload && systemctl enable --now baribiz-restore-drill.timer
systemctl start baribiz-restore-drill && journalctl -u baribiz-restore-drill -n 80   # first run by hand
```

For a real restore, follow [RESTORE-RUNBOOK.md](./RESTORE-RUNBOOK.md).
