#!/usr/bin/env bash
# Reference template for the server backup routine (no secrets inside).
# The live script may differ. Everything is configured through the environment,
# for example from a root-only file sourced by the caller.
#
# Required:
#   DATABASE_URL        PostgreSQL URL used by pg_dump (read from the env file, never printed)
#   BACKUP_AGE_RECIPIENT  age public key (age1...). The private key must NOT be on this host.
# Optional:
#   BACKUP_DIR          output directory            (default /var/backups/baribiz)
#   DATA_DIR            server data dir (licenses.json, server_sync_data.json, updates/)  (default /opt/baribiz/data)
#   TENANT_BACKUP_DIR   built-in per-shop export dir; included if it exists
#   BACKUP_KEEP         archives to keep            (default 14)
#   BACKUP_ENV_FILE     env file to source first    (default /etc/baribiz.env if readable)
#   BACKUP_STAMP_FILE   touched after a successful run; the server's alert engine pages if it is > 26 h old
set -euo pipefail
umask 077

ENV_FILE="${BACKUP_ENV_FILE:-/etc/baribiz.env}"
if [ -r "$ENV_FILE" ]; then
  set -a; . "$ENV_FILE"; set +a
fi

: "${DATABASE_URL:?DATABASE_URL is required}"
: "${BACKUP_AGE_RECIPIENT:?BACKUP_AGE_RECIPIENT (age public key) is required}"
BACKUP_DIR="${BACKUP_DIR:-/var/backups/baribiz}"
DATA_DIR="${DATA_DIR:-/opt/baribiz/data}"
BACKUP_KEEP="${BACKUP_KEEP:-14}"

stamp="$(date +%Y-%m-%d_%H%M%S)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$BACKUP_DIR"

# 1. Full database dump (custom format, compressed).
pg_dump --format=custom --no-owner "$DATABASE_URL" -f "$work/db.dump"

# 2. License store and other file state (missing files are skipped).
for f in licenses.json server_sync_data.json; do
  [ -f "$DATA_DIR/$f" ] && cp "$DATA_DIR/$f" "$work/$f"
done
[ -d "$DATA_DIR/updates" ] && cp -r "$DATA_DIR/updates" "$work/updates"
[ -n "${TENANT_BACKUP_DIR:-}" ] && [ -d "$TENANT_BACKUP_DIR" ] && cp -r "$TENANT_BACKUP_DIR" "$work/tenant-export"
[ -r "$ENV_FILE" ] && cp "$ENV_FILE" "$work/server.env"   # contains secrets: stays inside the encrypted archive only

# 3. tar + age encrypt, written via temp name then renamed.
out="$BACKUP_DIR/baribiz-$stamp.tar.gz.age"
tar -C "$work" -czf - . | age -r "$BACKUP_AGE_RECIPIENT" -o "$out.tmp"
mv "$out.tmp" "$out"

# 4. Retention.
ls -1t "$BACKUP_DIR"/baribiz-*.tar.gz.age 2>/dev/null | tail -n +"$((BACKUP_KEEP + 1))" | xargs -r rm -f --

if [ -n "${BACKUP_STAMP_FILE:-}" ]; then
  touch "$BACKUP_STAMP_FILE"
fi

echo "backup ok: $out"
# Off-host copy (rsync/rclone to another machine or bucket) is a separate step; configure it outside this file.
