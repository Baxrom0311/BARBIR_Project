# Ops notes: per-shop backup

The server script itself (for example `baribiz-backup.sh`) is not in this repository. This page describes what the Go server does by itself and what an external backup routine should expect. It contains no secrets.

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
