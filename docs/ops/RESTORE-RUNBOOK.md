# Restore runbook

Step-by-step procedures. Design and setup: [BACKUP-PITR.md](./BACKUP-PITR.md). Commands assume Debian/Ubuntu
PostgreSQL 16; change `16` to your major version, and `baribiz` to the database name in your
`DATABASE_URL`. **Rehearse on staging before you need it.** The monthly
drill does part A automatically.

## 0. Pick the procedure

| Situation | Procedure |
|---|---|
| Monthly check, or "are the backups any good?" | A (staging, latest) |
| Production server/disk/VM is gone | B (new production server) |
| Someone deleted or overwrote data at a known time | C (PITR on staging to just before it, then copy the rows back) |
| Only one shop's data is broken | D (per-shop export) or C limited to that shop |
| WAL-G backups unusable, or you need another PostgreSQL version | E (daily `pg_dump` archive) |

Before any procedure, write down the time, what happened, and who is doing what. Production keeps selling:
kassas work offline and their outbox re-pushes once the server answers again.

What you need, from the offline copy (BACKUP-PITR.md section 4): S3 endpoint/bucket/keys, the WAL-G private key and
passphrase, the `age` private identity, and `/etc/baribiz.env`.

---

## A. Restore to a staging database and verify row counts

Goal: a full copy of production at the latest point (or a chosen time) in a **separate** cluster on the
staging host, compared table by table with production.

1. **Prepare the staging host** (once): PostgreSQL 16 server packages, `wal-g`, and
   `/usr/local/bin/baribiz-walg` + `baribiz-rowcounts.sh`. Also `/etc/baribiz/walg-restore.env`: a copy of
   production `walg.env` with `WALG_PGP_KEY_PATH=/etc/baribiz/walg-backup-private.asc` and
   `WALG_PGP_KEY_PASSPHRASE=...`. Use mode `0640 root:postgres` for both files.
2. **Check the backup list:**
   ```bash
   sudo -u postgres env WALG_ENV_FILE=/etc/baribiz/walg-restore.env baribiz-walg backup-list --detail
   ```
   Note the newest `backup_name` and its `finish_time`. A restore target must be **after** the `finish_time`
   of the base backup you restore.
3. **Create an empty scratch cluster** on its own port (the Debian layout keeps config in `/etc`):
   ```bash
   pg_createcluster 16 restore --port 5434
   systemctl stop postgresql@16-restore
   rm -rf /var/lib/postgresql/16/restore && install -d -m 0700 -o postgres -g postgres /var/lib/postgresql/16/restore
   ```
4. **Fetch the base backup:**
   ```bash
   sudo -u postgres env WALG_ENV_FILE=/etc/baribiz/walg-restore.env \
     baribiz-walg backup-fetch /var/lib/postgresql/16/restore LATEST
   ```
   Use a backup name instead of `LATEST` when restoring to an older time: take the newest backup whose
   `finish_time` is before the target.
5. **Recovery settings.** Archiving must stay OFF: a restored copy must never push WAL into the
   production bucket. Create `/etc/postgresql/16/restore/conf.d/recovery.conf`:
   ```
   archive_mode = off
   restore_command = 'env WALG_ENV_FILE=/etc/baribiz/walg-restore.env /usr/local/bin/baribiz-walg wal-fetch %f %p'
   recovery_target_timeline = 'latest'
   # Latest point: leave the next two lines out. Point in time (procedure C), for example:
   # recovery_target_time = '2026-12-28 14:05:00+05'
   # recovery_target_action = 'promote'
   listen_addresses = 'localhost'
   shared_preload_libraries = ''
   ```
   If `postgresql.auto.conf` came with the backup and sets `archive_mode`/`archive_command`, add the same
   `archive_mode = off` line at the end of that file too (auto.conf wins over conf.d).
   Then mark recovery:
   ```bash
   sudo -u postgres touch /var/lib/postgresql/16/restore/recovery.signal
   ```
6. **Start and watch recovery:**
   ```bash
   systemctl start postgresql@16-restore
   tail -f /var/log/postgresql/postgresql-16-restore.log
   ```
   Wait for `archive recovery complete` / `database system is ready to accept connections`. Then check:
   ```bash
   sudo -u postgres psql -p 5434 -Atc "SELECT pg_is_in_recovery();"   # must be f
   ```
   If it stopped with `recovery target ... before consistent point`, the target is earlier than the base
   backup's finish time: go back to step 3 with an older backup.
7. **Row counts, production vs restore** (from a host that can reach both; production is read only):
   ```bash
   baribiz-rowcounts.sh "$PROD_DATABASE_URL" > /tmp/prod.tsv
   sudo -u postgres baribiz-rowcounts.sh "host=/var/run/postgresql port=5434 dbname=baribiz" > /tmp/restore.tsv
   LC_ALL=C join -t $'\t' -a1 -a2 -e MISSING -o 0,1.2,2.2 /tmp/prod.tsv /tmp/restore.tsv | column -t
   ```
   Expected: the same tables, and counts equal or slightly lower in the restore (production kept receiving
   events after the target). `MISSING` in either column, or a big gap in `sales`/`sale_items`/`sync_log`,
   is a failure: stop and investigate before trusting this backup.
8. **Freshness and RPO:**
   ```bash
   sudo -u postgres psql -p 5434 -d baribiz -Atc "SELECT max(received_at), now() - max(received_at) FROM sync_log;"
   ```
9. **Application check** (optional; this is what a staging server does, see STAGING.md): start a staging
   `baribiz-server` with `DATABASE_URL` pointing at port 5434 and the staging env. Then
   `curl -s localhost:<staging port>/health` should show `"db_status":"ok"`.
10. **Clean up** when done: `pg_dropcluster 16 restore --stop`. The restore contains real customer data,
    so do not leave copies around.

## B. Production is gone: restore a new production server

Target: RTO ≤ 4 h. Kassas keep selling offline the whole time.

1. **New VM** with the same OS family and PostgreSQL **major version** as before. Install `baribiz-server`
   the usual way (deploy routine) but **do not start it yet**.
2. Follow A.2–A.6 on the new server **as the main cluster**: stop `postgresql@16-main`, empty
   `/var/lib/postgresql/16/main`, then `backup-fetch ... LATEST`. Use the same `recovery.conf` with
   `archive_mode = off` and no target, then `recovery.signal`, then start. The env must point at the
   **private** key for the restore; production normally holds only the public key.
3. After `pg_is_in_recovery() = f`:
   - delete `conf.d/recovery.conf` and put the normal `conf.d/baribiz-walg.conf` in place;
   - **use a new WAL-G prefix** (`WALG_S3_PREFIX=.../pg-prod-2026-12-28`) in the production `walg.env`
     with the public key again, so the new timeline never mixes with the old history. Keep the old prefix
     untouched until the new one has a verified drill;
   - `systemctl restart postgresql`, then check `pg_stat_archiver`, then start `baribiz-basebackup` by hand.
4. Restore the server files from the newest daily archive (procedure E steps 1–2): `licenses.json`,
   `server_sync_data.json`, `updates/`, and `/etc/baribiz.env` (compare with your offline copy).
5. Start `baribiz-server` and check `/health`. Point DNS at the new IP (keep a low TTL on the API record in
   normal times so this is quick). TLS: re-issue the certificate.
6. **Lost tail.** Events from the last minutes before the crash may be missing (RPO). Kassas re-push
   whatever is still `pending`. Events they marked `synced` that the server lost need a manual re-push:
   there is no command for it yet (MASTER-PLAN 8). Compare per-shop `max(received_at)` with the shops'
   last-heartbeat times and call the affected shops.
7. Re-enable the timers, run the restore drill against the new prefix, and write a short incident report
   (how long each step took: that is your real RTO).

## C. Undo a mistake (point in time)

1. Find the moment just **before** the bad change: the time of the `DELETE`, the deploy, or the bad sync.
   PostgreSQL logs, `sync_log.received_at` and server logs help. Use an explicit time zone (`+05`).
2. Do procedure A with `recovery_target_time = '<that moment>'` and `recovery_target_action = 'promote'`.
   Use a base backup that finished before the target.
3. Check that the data looks right on the restore (counts, the affected rows).
4. Copy back **only what is needed**, never the whole database over production:
   - selected rows: on the restore run `\copy (SELECT * FROM <table> WHERE shop_id = '...' AND ...) TO 'rows.csv' CSV HEADER`.
     On production, inside one transaction, `\copy` the file into a temp table and then run a reviewed
     `INSERT INTO <table> SELECT * FROM tmp ON CONFLICT DO NOTHING`. Check the row count before you `COMMIT`;
   - or export that shop with the per-shop format and use `cmd/tenantrestore` (procedure D).
5. Record what was copied and why (future audit_log).

## D. One shop

Per-shop NDJSON exports (`TENANT_BACKUP_DIR/<shop>/<date>.ndjson.gz[.age]`, also inside every daily archive)
restore with `backend/cmd/tenantrestore` into a shop id, as described in [README.md](./README.md). They
have daily granularity. For a more recent state, do C first and export the shop from the restored copy.

## E. From the daily `pg_dump` archive (layer B)

Use this when WAL-G cannot be used, or to move to another PostgreSQL major version.

1. **Download** the newest (or chosen) archive:
   ```bash
   rclone lsf baribizs3:<bucket>/baribiz/daily | sort | tail -n 3
   rclone copyto baribizs3:<bucket>/baribiz/daily/baribiz-2026-12-28_031500.tar.gz.age ./b.tar.gz.age
   ```
   (aws: `aws --endpoint-url <endpoint> s3 cp s3://<bucket>/baribiz/daily/<name> ./b.tar.gz.age`)
2. **Decrypt and unpack** on the restore host (the private identity never goes to production):
   ```bash
   mkdir -m 0700 x && age -d -i /secure/baribiz-age-identity.txt b.tar.gz.age | tar -xzf - -C x
   ls x    # db.dump licenses.json server_sync_data.json updates/ tenant-export/ server.env
   ```
3. **Restore into an empty database:**
   ```bash
   sudo -u postgres createdb -p 5434 baribiz_restore
   sudo -u postgres pg_restore -p 5434 -d baribiz_restore --no-owner --no-privileges --exit-on-error x/db.dump
   ```
   For production, create the application role first, then restore with `--role=<app role>` or fix
   ownership afterwards.
4. **Verify** with A.7 (`baribiz-rowcounts.sh` against both, then `join`).
5. `x/` contains secrets (`server.env`): delete it (`rm -rf x b.tar.gz.age`) when done.

The automated version of E is `DRILL_MODE=dump baribiz-restore-drill.sh`.

## F. Today's live setup (local age archive, before S3)

Until the S3 bucket exists, production runs the simple `/usr/local/bin/baribiz-backup.sh`
(copy: [baribiz-backup.sh](./baribiz-backup.sh)): nightly and before every deploy it writes
`/var/backups/baribiz/baribiz-YYYYMMDD-HHMM.tar.age` (plain tar of `db.dump`, `state.tgz`, `baribiz.env`),
encrypted to `/etc/baribiz-backup.pub`. The private identity is only on the owner's machine
(`~/.baribiz-backup-age.key`), never on the server. Local copies are kept 14 days.

Drill (run from the owner's machine; the decrypted dump goes back only to the same server and is deleted):

```bash
f=$(ssh go-judge 'ls -1 /var/backups/baribiz/*.tar.age | tail -1')
mkdir -m 0700 drill && cd drill
ssh go-judge "sudo cat $f" > b.age
age -d -i ~/.baribiz-backup-age.key b.age | tar -xf - db.dump      # never extract baribiz.env here
scp -q db.dump go-judge:/tmp/drill.dump && cd .. && rm -rf drill
ssh go-judge 'sudo chown postgres /tmp/drill.dump
  sudo -u postgres createdb baribiz_drill
  sudo -u postgres pg_restore --no-owner --no-acl -d baribiz_drill /tmp/drill.dump
  # row counts of every public table in both databases, then diff (A.7 does the same)
  sudo -u postgres dropdb baribiz_drill; sudo rm -f /tmp/drill.dump'
```

Drill log:

| Date | Archive | Result |
|------|---------|--------|
| 2026-12-30 | baribiz-20261230-1613.tar.age | restored cleanly; 68/68 tables identical row counts to production (sales 1072, sync_log 1559, tenants 3), migrations 041 |

Gap: this archive lives on the same server. Losing the server loses the backups too, until the `offsite`
rclone remote (S3) is configured. That is the top open item in [BACKUP-PITR.md](./BACKUP-PITR.md).
