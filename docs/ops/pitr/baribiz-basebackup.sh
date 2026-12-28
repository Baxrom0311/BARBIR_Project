#!/usr/bin/env bash
# baribiz-basebackup.sh — daily WAL-G base backup + retention (14 days PITR + 12 monthly).
# Install: install -m 0755 baribiz-basebackup.sh /usr/local/bin/baribiz-basebackup.sh
# Runs as the postgres user from baribiz-basebackup.timer (docs/ops/systemd). Needs wal-g, jq.
#
# What it does:
#   1. wal-g backup-push of the production data directory (full backup, encrypted, to S3).
#   2. Monthly copy: if no backup of the current month is marked permanent yet, the new one is marked
#      (wal-g backup-mark). Permanent backups older than BARIBIZ_MONTHLY_KEEP months are unmarked.
#   3. wal-g delete retain FULL $BARIBIZ_RETAIN_FULL: drops older full backups and the WAL only they
#      needed. Permanent backups (and their WAL) are kept by wal-g.
#   4. Writes $BACKUP_STATUS_DIR/basebackup.last_success (Unix time) for the server's /metrics.
# Any failure exits non-zero, so systemd marks the unit failed and OnFailure= sends the alert.
#
# Settings come from /etc/baribiz/walg.env (see walg.env.example).
set -euo pipefail
umask 027

ENV_FILE="${WALG_ENV_FILE:-/etc/baribiz/walg.env}"
if [ ! -r "$ENV_FILE" ]; then
  echo "basebackup: $ENV_FILE is not readable" >&2
  exit 2
fi
set -a
# shellcheck disable=SC1090
. "$ENV_FILE"
set +a

WALG="${BARIBIZ_WALG:-/usr/local/bin/baribiz-walg}"
: "${BARIBIZ_PGDATA:?BARIBIZ_PGDATA (data directory) is required in $ENV_FILE}"
RETAIN_FULL="${BARIBIZ_RETAIN_FULL:-15}"
MONTHLY_KEEP="${BARIBIZ_MONTHLY_KEEP:-12}"
STATUS_DIR="${BACKUP_STATUS_DIR:-/var/lib/baribiz/backup-status}"

case "$RETAIN_FULL" in ''|*[!0-9]*) echo "basebackup: BARIBIZ_RETAIN_FULL must be a number" >&2; exit 2 ;; esac
case "$MONTHLY_KEEP" in ''|*[!0-9]*) echo "basebackup: BARIBIZ_MONTHLY_KEEP must be a number" >&2; exit 2 ;; esac
if [ "$RETAIN_FULL" -lt 2 ]; then
  # A typo here would delete almost all history: refuse instead.
  echo "basebackup: BARIBIZ_RETAIN_FULL=$RETAIN_FULL is too small (minimum 2, normal 15)" >&2
  exit 2
fi
command -v jq >/dev/null || { echo "basebackup: jq is not installed" >&2; exit 2; }

log() { echo "basebackup: $*"; }

# 1. Base backup.
log "backup-push $BARIBIZ_PGDATA"
"$WALG" backup-push "$BARIBIZ_PGDATA"

# 2. Monthly permanent copy.
list="$("$WALG" backup-list --detail --json)"
latest="$(jq -r 'max_by(.start_time) | .backup_name // empty' <<<"$list")"
if [ -z "$latest" ]; then
  echo "basebackup: backup-list shows no backup right after backup-push" >&2
  exit 1
fi
month="$(date -u +%Y-%m)"
if jq -e --arg m "$month" 'any(.[]; (.is_permanent == true) and (.start_time | startswith($m)))' <<<"$list" >/dev/null; then
  log "monthly copy for $month already marked"
else
  log "marking $latest as the permanent monthly copy for $month"
  "$WALG" backup-mark "$latest"
fi
cutoff="$(date -u -d "-$MONTHLY_KEEP months" +%Y-%m-%dT%H:%M:%SZ)"
jq -r --arg c "$cutoff" '.[] | select((.is_permanent == true) and (.start_time < $c)) | .backup_name' <<<"$list" |
  while read -r old; do
    [ -n "$old" ] || continue
    log "monthly copy $old is older than $MONTHLY_KEEP months: unmarking (retention will delete it)"
    "$WALG" backup-mark -i "$old"
  done

# 3. Retention of the daily window.
log "delete retain FULL $RETAIN_FULL"
"$WALG" delete retain FULL "$RETAIN_FULL" --confirm

# 4. Status for /metrics.
if [ -d "$STATUS_DIR" ] && [ -w "$STATUS_DIR" ]; then
  date +%s >"$STATUS_DIR/.basebackup.tmp"
  chmod 0644 "$STATUS_DIR/.basebackup.tmp"
  mv "$STATUS_DIR/.basebackup.tmp" "$STATUS_DIR/basebackup.last_success"
else
  echo "basebackup: $STATUS_DIR is not writable, the /metrics timestamp was not updated" >&2
fi
log "ok: $latest"
