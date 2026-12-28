#!/usr/bin/env bash
# Reference template for the server backup routine (no secrets inside).
# The live script may differ. Everything is configured through the environment,
# for example from a root-only file sourced by the caller.
#
# This is the DAILY LOGICAL backup (pg_dump + server files, age-encrypted). It complements the continuous
# WAL-G backup (docs/ops/BACKUP-PITR.md): the dump is portable across PostgreSQL versions and also holds
# licenses.json and the other files that are not in the database.
#
# Required:
#   DATABASE_URL          PostgreSQL URL used by pg_dump (read from the env file, never printed)
#   BACKUP_AGE_RECIPIENT  age public key (age1...). The private key must NOT be on this host.
# Optional:
#   BACKUP_DIR            output directory            (default /var/backups/baribiz)
#   DATA_DIR              server data dir (licenses.json, server_sync_data.json, updates/)  (default /opt/baribiz/data)
#   TENANT_BACKUP_DIR     built-in per-shop export dir; included if it exists
#   BACKUP_KEEP           local archives to keep      (default 14)
#   BACKUP_ENV_FILE       env file to source first    (default /etc/baribiz.env if readable)
#   BACKUP_OFFSITE_ENV_FILE  second env file with the offsite settings (default /etc/baribiz/backup.env if readable)
#   BACKUP_STATUS_DIR     status files for the server's /metrics (default /var/lib/baribiz/backup-status)
#   BACKUP_STAMP_FILE     touched after a successful local run; the server's alert engine pages if it is > 26 h old
# Offsite copy to S3-compatible storage (set ONE of the two; see backup.env.example):
#   BACKUP_RCLONE_REMOTE  rclone destination, e.g. "baribizs3:CHANGE-ME-bucket/daily" (remote defined in
#                         rclone.conf or through RCLONE_CONFIG_<NAME>_* variables)
#   BACKUP_S3_URI         aws cli destination, e.g. "s3://CHANGE-ME-bucket/daily"; with BACKUP_S3_ENDPOINT
#                         for non-AWS providers and AWS_ACCESS_KEY_ID / AWS_SECRET_ACCESS_KEY / AWS_DEFAULT_REGION
#   BACKUP_OFFSITE_KEEP_DAYS  remote dailies kept (default 35); archives made on the 1st of a month are kept
#                         BACKUP_OFFSITE_KEEP_MONTHS months (default 12)
#   BACKUP_OFFSITE_PRUNE  false = never delete remotely (bucket lifecycle rule or object lock does it)
#
# Exit codes: 0 ok, 1 local backup failed, 3 local backup ok but OFFSITE NOT CONFIGURED,
# 4 local backup ok but the offsite upload failed or could not be verified. Anything non-zero must alert
# (systemd OnFailure=, see docs/ops/systemd/baribiz-backup.service).
set -euo pipefail
umask 077

ENV_FILE="${BACKUP_ENV_FILE:-/etc/baribiz.env}"
if [ -r "$ENV_FILE" ]; then
  set -a; . "$ENV_FILE"; set +a
fi
OFFSITE_ENV_FILE="${BACKUP_OFFSITE_ENV_FILE:-/etc/baribiz/backup.env}"
if [ -r "$OFFSITE_ENV_FILE" ]; then
  set -a; . "$OFFSITE_ENV_FILE"; set +a
fi

: "${DATABASE_URL:?DATABASE_URL is required}"
: "${BACKUP_AGE_RECIPIENT:?BACKUP_AGE_RECIPIENT (age public key) is required}"
BACKUP_DIR="${BACKUP_DIR:-/var/backups/baribiz}"
DATA_DIR="${DATA_DIR:-/opt/baribiz/data}"
BACKUP_KEEP="${BACKUP_KEEP:-14}"
STATUS_DIR="${BACKUP_STATUS_DIR:-/var/lib/baribiz/backup-status}"
OFFSITE_KEEP_DAYS="${BACKUP_OFFSITE_KEEP_DAYS:-35}"
OFFSITE_KEEP_MONTHS="${BACKUP_OFFSITE_KEEP_MONTHS:-12}"
OFFSITE_PRUNE="${BACKUP_OFFSITE_PRUNE:-true}"

stamp="$(date +%Y-%m-%d_%H%M%S)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p "$BACKUP_DIR"

# write_status <kind>: Unix time of this success for /metrics (baribiz_backup_last_success_timestamp_seconds).
write_status() {
  [ -d "$STATUS_DIR" ] || install -d -m 0755 "$STATUS_DIR" 2>/dev/null || return 0
  date +%s >"$STATUS_DIR/.$1.tmp" && chmod 0644 "$STATUS_DIR/.$1.tmp" && mv "$STATUS_DIR/.$1.tmp" "$STATUS_DIR/$1.last_success" || true
}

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
name="baribiz-$stamp.tar.gz.age"
out="$BACKUP_DIR/$name"
tar -C "$work" -czf - . | age -r "$BACKUP_AGE_RECIPIENT" -o "$out.tmp"
mv "$out.tmp" "$out"

# 4. Local retention.
ls -1t "$BACKUP_DIR"/baribiz-*.tar.gz.age 2>/dev/null | tail -n +"$((BACKUP_KEEP + 1))" | xargs -r rm -f --

if [ -n "${BACKUP_STAMP_FILE:-}" ]; then
  touch "$BACKUP_STAMP_FILE"
fi

echo "backup ok: $out"
write_status daily

# 5. Offsite copy (the archive is already encrypted with age; the bucket never sees plaintext).
local_size="$(stat -c %s "$out")"

# keep_remote <file name>: true while a remote archive is inside the retention window.
keep_remote() {
  local d day age_days
  d="$(sed -nE 's/^baribiz-([0-9]{4}-[0-9]{2}-[0-9]{2})_[0-9]{6}\.tar\.gz\.age$/\1/p' <<<"$1")"
  [ -n "$d" ] || return 0   # not ours: never touch it
  age_days=$(( ( $(date -u +%s) - $(date -u -d "$d" +%s) ) / 86400 ))
  [ "$age_days" -le "$OFFSITE_KEEP_DAYS" ] && return 0
  day="${d##*-}"
  [ "$day" = "01" ] && [ "$age_days" -le $((OFFSITE_KEEP_MONTHS * 31)) ] && return 0
  return 1
}

if [ -n "${BACKUP_RCLONE_REMOTE:-}" ]; then
  remote="${BACKUP_RCLONE_REMOTE%/}"
  if ! rclone copyto "$out" "$remote/$name"; then
    echo "OFFSITE UPLOAD FAILED: rclone copyto $remote/$name" >&2
    exit 4
  fi
  remote_size="$(rclone lsf --format s --files-only "$remote/$name" 2>/dev/null | head -n 1 || true)"
  if [ "$remote_size" != "$local_size" ]; then
    echo "OFFSITE VERIFY FAILED: $remote/$name is '${remote_size:-missing}' bytes, local $local_size" >&2
    exit 4
  fi
  echo "offsite ok: $remote/$name ($remote_size bytes)"
  write_status offsite
  if [ "$OFFSITE_PRUNE" = "true" ]; then
    rclone lsf --files-only --include 'baribiz-*.tar.gz.age' "$remote" | while read -r f; do
      keep_remote "$f" || rclone deletefile "$remote/$f" || echo "warning: could not delete old $remote/$f" >&2
    done || echo "warning: offsite retention failed (the new copy is safe)" >&2
  fi
elif [ -n "${BACKUP_S3_URI:-}" ]; then
  uri="${BACKUP_S3_URI%/}"
  ep=()
  [ -n "${BACKUP_S3_ENDPOINT:-}" ] && ep=(--endpoint-url "$BACKUP_S3_ENDPOINT")
  if ! aws "${ep[@]}" s3 cp --only-show-errors "$out" "$uri/$name"; then
    echo "OFFSITE UPLOAD FAILED: aws s3 cp $uri/$name" >&2
    exit 4
  fi
  remote_size="$(aws "${ep[@]}" s3 ls "$uri/$name" 2>/dev/null | awk -v n="$name" '$4 == n {print $3}' | head -n 1 || true)"
  if [ "$remote_size" != "$local_size" ]; then
    echo "OFFSITE VERIFY FAILED: $uri/$name is '${remote_size:-missing}' bytes, local $local_size" >&2
    exit 4
  fi
  echo "offsite ok: $uri/$name ($remote_size bytes)"
  write_status offsite
  if [ "$OFFSITE_PRUNE" = "true" ]; then
    aws "${ep[@]}" s3 ls "$uri/" | awk '{print $4}' | grep -E '^baribiz-.*\.tar\.gz\.age$' | while read -r f; do
      keep_remote "$f" || aws "${ep[@]}" s3 rm --only-show-errors "$uri/$f" || echo "warning: could not delete old $uri/$f" >&2
    done || echo "warning: offsite retention failed (the new copy is safe)" >&2
  fi
else
  echo "OFFSITE NOT CONFIGURED: set BACKUP_RCLONE_REMOTE or BACKUP_S3_URI (see docs/ops/backup.env.example)." >&2
  echo "The archive exists only on this server: if the server dies, it is lost with it." >&2
  exit 3
fi
