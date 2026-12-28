#!/usr/bin/env bash
# baribiz-restore-drill.sh — monthly restore drill. Restores the newest backup into a SCRATCH PostgreSQL
# cluster (own data dir, own port, unix socket only, archiving forced off), prints the row count of every
# table, checks the result and exits non-zero on any failure.
#
# Run it as root on the restore/staging host (NOT on production: that host must not hold the private
# decryption key). Installed with baribiz-restore-drill.timer (docs/ops/systemd), or by hand:
#   DRILL_MODE=pitr /usr/local/bin/baribiz-restore-drill.sh      # WAL-G base backup + WAL replay (default)
#   DRILL_MODE=dump /usr/local/bin/baribiz-restore-drill.sh      # newest daily pg_dump archive (age)
#
# Settings: environment, or /etc/baribiz/drill.env (DRILL_ENV_FILE). All optional unless noted:
#   DRILL_MODE               pitr | dump                                   (default pitr)
#   DRILL_DIR                scratch directory, wiped at start            (default /var/tmp/baribiz-drill)
#   DRILL_PORT               scratch cluster port (socket only)           (default 5439)
#   DRILL_DBNAME             database to check inside the restore         (default baribiz)
#   DRILL_REQUIRED_TABLES    tables that must exist                       (default "products sales sale_items shifts sync_log")
#   DRILL_NONEMPTY_TABLES    tables that must have rows                   (default "products sync_log")
#   DRILL_MAX_DATA_AGE_HOURS newest sync_log.received_at must be younger  (default 48, 0 = skip)
#   DRILL_TIMEOUT_SEC        max time for recovery / restore              (default 3600)
#   DRILL_BACKUP             pitr: backup name to fetch                   (default LATEST)
#   DRILL_KEEP               true = leave the scratch cluster running for inspection
#   DRILL_REPORT_DIR         row-count reports are kept here              (default /var/lib/baribiz/drill)
#   BACKUP_STATUS_DIR        restore_drill.last_success is written here   (default /var/lib/baribiz/backup-status)
#   WALG_ENV_FILE            pitr: wal-g env WITH the private key         (default /etc/baribiz/walg-restore.env)
#   DRILL_AGE_IDENTITY       dump: age private key file                   (required for dump mode)
#   BACKUP_RCLONE_REMOTE / BACKUP_S3_URI (+ BACKUP_S3_ENDPOINT, AWS_*)   dump: where the archives are
#                            (same meaning as in baribiz-backup.sh; neither set = newest file in BACKUP_DIR)
#   DRILL_TELEGRAM_BOT_TOKEN, DRILL_TELEGRAM_CHAT_ID                      optional result message
set -euo pipefail
umask 077

DRILL_ENV_FILE="${DRILL_ENV_FILE:-/etc/baribiz/drill.env}"
if [ -r "$DRILL_ENV_FILE" ]; then
  set -a
  # shellcheck disable=SC1090
  . "$DRILL_ENV_FILE"
  set +a
fi

MODE="${DRILL_MODE:-pitr}"
WORK="${DRILL_DIR:-/var/tmp/baribiz-drill}"
PORT="${DRILL_PORT:-5439}"
DBNAME="${DRILL_DBNAME:-baribiz}"
REQUIRED="${DRILL_REQUIRED_TABLES:-products sales sale_items shifts sync_log}"
NONEMPTY="${DRILL_NONEMPTY_TABLES:-products sync_log}"
MAX_AGE_H="${DRILL_MAX_DATA_AGE_HOURS:-48}"
TIMEOUT="${DRILL_TIMEOUT_SEC:-3600}"
KEEP="${DRILL_KEEP:-false}"
REPORT_DIR="${DRILL_REPORT_DIR:-/var/lib/baribiz/drill}"
STATUS_DIR="${BACKUP_STATUS_DIR:-/var/lib/baribiz/backup-status}"
WALG="${BARIBIZ_WALG:-/usr/local/bin/baribiz-walg}"
ROWCOUNTS="${BARIBIZ_ROWCOUNTS:-/usr/local/bin/baribiz-rowcounts.sh}"
PG_USER="${DRILL_OS_USER:-postgres}"
export WALG_ENV_FILE="${WALG_ENV_FILE:-/etc/baribiz/walg-restore.env}"

DATA="$WORK/data"
LOGFILE="$WORK/postgres.log"
PG_BIN=""
started=0
t0="$(date +%s)"

log() { echo "drill: $*"; }

notify() {
  [ -n "${DRILL_TELEGRAM_BOT_TOKEN:-}" ] && [ -n "${DRILL_TELEGRAM_CHAT_ID:-}" ] || return 0
  # The token goes through curl's stdin config, so it never shows up in the process list.
  printf 'url = "https://api.telegram.org/bot%s/sendMessage"\n' "$DRILL_TELEGRAM_BOT_TOKEN" |
    curl -fsS --max-time 15 -K - --data-urlencode "chat_id=$DRILL_TELEGRAM_CHAT_ID" \
      --data-urlencode "text=BariBiz restore drill ($MODE, $(hostname)): $1" >/dev/null || true
}

fail() {
  echo "DRILL FAILED: $*" >&2
  if [ -f "$LOGFILE" ]; then
    echo "--- last lines of $LOGFILE ---" >&2
    tail -n 30 "$LOGFILE" >&2 || true
  fi
  notify "FAILED: $*"
  exit 1
}

as_pg() { runuser -u "$PG_USER" -- env WALG_ENV_FILE="$WALG_ENV_FILE" "$@"; }

psql_scratch() {
  local db="$1"
  shift
  as_pg "$PG_BIN/psql" -h "$WORK" -p "$PORT" -d "$db" -X -A -t -q -v ON_ERROR_STOP=1 "$@"
}

cleanup() {
  if [ "$KEEP" = "true" ]; then
    [ "$started" = 1 ] && log "DRILL_KEEP=true: scratch cluster left running (socket $WORK, port $PORT); stop it with: runuser -u $PG_USER -- $PG_BIN/pg_ctl -D $DATA stop"
    return
  fi
  if [ "$started" = 1 ]; then
    as_pg "$PG_BIN/pg_ctl" -D "$DATA" -m fast -w stop >/dev/null 2>&1 || true
  fi
  rm -rf "$WORK"
}
trap cleanup EXIT

pick_pg_bin() {
  local want="${1:-}"
  if [ -n "${DRILL_PG_BIN:-}" ]; then
    PG_BIN="$DRILL_PG_BIN"
  elif [ -n "$want" ] && [ -x "/usr/lib/postgresql/$want/bin/postgres" ]; then
    PG_BIN="/usr/lib/postgresql/$want/bin"
  else
    PG_BIN="$(ls -d /usr/lib/postgresql/*/bin 2>/dev/null | sort -V | tail -n 1 || true)"
  fi
  [ -n "$PG_BIN" ] && [ -x "$PG_BIN/pg_ctl" ] || fail "PostgreSQL server binaries not found (install postgresql-<major> or set DRILL_PG_BIN)"
  if [ -n "$want" ] && [ "$("$PG_BIN/postgres" --version | grep -oE '[0-9]+' | head -n 1)" != "$want" ]; then
    fail "backup is PostgreSQL $want but $PG_BIN is another major version; install postgresql-$want"
  fi
}

# Settings that make the scratch cluster safe: no TCP, no archiving (a restored cluster must never push
# WAL into the production bucket), no preload libraries the host may lack.
scratch_settings() {
  cat <<EOF
# --- baribiz restore drill overrides ---
listen_addresses = ''
port = $PORT
unix_socket_directories = '$WORK'
archive_mode = off
archive_command = ''
shared_preload_libraries = ''
ssl = off
logging_collector = off
EOF
}

start_scratch() {
  local started_at
  started_at="$(date +%s)"
  as_pg "$PG_BIN/pg_ctl" -D "$DATA" -l "$LOGFILE" -w -t "$TIMEOUT" start >/dev/null ||
    fail "scratch cluster did not become ready within ${TIMEOUT}s"
  started=1
  log "scratch cluster ready after $(($(date +%s) - started_at))s"
}

restore_pitr() {
  command -v wal-g >/dev/null || [ -x /usr/local/bin/wal-g ] || fail "wal-g is not installed"
  [ -r "$WALG_ENV_FILE" ] || fail "$WALG_ENV_FILE is not readable (wal-g settings with the private key)"
  log "backup-fetch ${DRILL_BACKUP:-LATEST} -> $DATA"
  install -d -m 0700 -o "$PG_USER" -g "$PG_USER" "$DATA"
  as_pg "$WALG" backup-fetch "$DATA" "${DRILL_BACKUP:-LATEST}" || fail "wal-g backup-fetch failed"
  [ -f "$DATA/PG_VERSION" ] || fail "fetched data directory has no PG_VERSION"
  pick_pg_bin "$(cat "$DATA/PG_VERSION")"

  # Debian/Ubuntu keep postgresql.conf and pg_hba.conf in /etc, so the backup has none: write our own.
  # postgresql.auto.conf (ALTER SYSTEM) wins over postgresql.conf, so the overrides go there too.
  {
    scratch_settings
    echo "restore_command = '$WALG wal-fetch %f %p'"
    echo "recovery_target_timeline = 'latest'"
    # hot_standby off: pg_ctl -w then waits for the END of recovery, and the primary's
    # max_connections & co. need not match this host.
    echo "hot_standby = off"
  } >"$DATA/postgresql.conf"
  scratch_settings >>"$DATA/postgresql.auto.conf"
  echo "local all all peer" >"$DATA/pg_hba.conf"
  : >"$DATA/pg_ident.conf"
  rm -f "$DATA/standby.signal" "$DATA/postmaster.pid"
  touch "$DATA/recovery.signal"
  chown -R "$PG_USER:$PG_USER" "$DATA"
  chmod 0700 "$DATA"

  log "replaying WAL from the archive (this is the measured restore time)"
  start_scratch
  local i
  for i in $(seq 1 60); do
    [ "$(psql_scratch postgres -c 'SELECT pg_is_in_recovery()')" = "f" ] && return 0
    sleep 2
  done
  fail "cluster is still in recovery after the WAL replay"
}

newest_archive() {
  local name
  if [ -n "${BACKUP_RCLONE_REMOTE:-}" ]; then
    name="$(rclone lsf --files-only --include 'baribiz-*.tar.gz.age' "$BACKUP_RCLONE_REMOTE" | LC_ALL=C sort | tail -n 1)"
    [ -n "$name" ] || fail "no baribiz-*.tar.gz.age in $BACKUP_RCLONE_REMOTE"
    rclone copyto "$BACKUP_RCLONE_REMOTE/$name" "$WORK/$name" || fail "rclone download of $name failed"
  elif [ -n "${BACKUP_S3_URI:-}" ]; then
    local ep=()
    [ -n "${BACKUP_S3_ENDPOINT:-}" ] && ep=(--endpoint-url "$BACKUP_S3_ENDPOINT")
    name="$(aws "${ep[@]}" s3 ls "${BACKUP_S3_URI%/}/" | awk '{print $4}' | grep -E '^baribiz-.*\.tar\.gz\.age$' | LC_ALL=C sort | tail -n 1 || true)"
    [ -n "$name" ] || fail "no baribiz-*.tar.gz.age in $BACKUP_S3_URI"
    aws "${ep[@]}" s3 cp --only-show-errors "${BACKUP_S3_URI%/}/$name" "$WORK/$name" || fail "aws download of $name failed"
  else
    local dir="${BACKUP_DIR:-/var/backups/baribiz}"
    name="$(cd "$dir" 2>/dev/null && ls -1 baribiz-*.tar.gz.age 2>/dev/null | LC_ALL=C sort | tail -n 1 || true)"
    [ -n "$name" ] || fail "no baribiz-*.tar.gz.age in $dir"
    cp "$dir/$name" "$WORK/$name"
  fi
  echo "$name"
}

restore_dump() {
  [ -n "${DRILL_AGE_IDENTITY:-}" ] && [ -r "$DRILL_AGE_IDENTITY" ] || fail "DRILL_AGE_IDENTITY (age private key file) is required for dump mode"
  command -v age >/dev/null || fail "age is not installed"
  local name
  name="$(newest_archive)"
  log "archive: $name"
  mkdir -p "$WORK/x"
  age -d -i "$DRILL_AGE_IDENTITY" "$WORK/$name" | tar -xzf - -C "$WORK/x" || fail "decrypt/unpack of $name failed"
  [ -s "$WORK/x/db.dump" ] || fail "$name contains no db.dump"

  pick_pg_bin ""
  install -d -m 0700 -o "$PG_USER" -g "$PG_USER" "$DATA"
  as_pg "$PG_BIN/initdb" -D "$DATA" -U "$PG_USER" --auth-local=peer --auth-host=reject -E UTF8 >/dev/null || fail "initdb failed"
  scratch_settings >>"$DATA/postgresql.conf"
  chown -R "$PG_USER:$PG_USER" "$WORK/x"
  start_scratch
  psql_scratch postgres -c "CREATE DATABASE \"$DBNAME\"" || fail "CREATE DATABASE failed"
  log "pg_restore into scratch database $DBNAME"
  as_pg "$PG_BIN/pg_restore" -h "$WORK" -p "$PORT" -d "$DBNAME" --no-owner --no-privileges --exit-on-error "$WORK/x/db.dump" ||
    fail "pg_restore failed"
}

# ---------------------------------------------------------------------------------------------------
[ "$(id -u)" -eq 0 ] || fail "run as root (it creates the scratch cluster as $PG_USER)"
case "$MODE" in pitr | dump) ;; *) fail "DRILL_MODE must be pitr or dump" ;; esac
case "$MAX_AGE_H" in '' | *[!0-9]*) fail "DRILL_MAX_DATA_AGE_HOURS must be a number" ;; esac
[ -x "$ROWCOUNTS" ] || fail "$ROWCOUNTS not found (install baribiz-rowcounts.sh)"

rm -rf "$WORK"
install -d -m 0700 -o "$PG_USER" -g "$PG_USER" "$WORK"

if [ "$MODE" = pitr ]; then restore_pitr; else restore_dump; fi
restore_secs=$(($(date +%s) - t0))

[ "$(psql_scratch postgres -c "SELECT count(*) FROM pg_database WHERE datname = '$DBNAME'")" = "1" ] ||
  fail "database $DBNAME is not in the restore (set DRILL_DBNAME)"

# Row counts of every table.
report="$WORK/rowcounts.tsv"
as_pg "$ROWCOUNTS" "host=$WORK port=$PORT dbname=$DBNAME" >"$report" || fail "row count query failed"
echo
printf '%-32s %14s\n' "TABLE" "ROWS"
while IFS=$'\t' read -r t n; do printf '%-32s %14s\n' "$t" "$n"; done <"$report"
echo

problems=()
for t in $REQUIRED; do
  grep -q "^$t"$'\t' "$report" || problems+=("table $t is missing")
done
for t in $NONEMPTY; do
  n="$(awk -F'\t' -v t="$t" '$1 == t {print $2}' "$report")"
  [ -n "$n" ] && [ "$n" -gt 0 ] || problems+=("table $t has no rows")
done
age_secs=""
if grep -q "^sync_log"$'\t' "$report"; then
  age_secs="$(psql_scratch "$DBNAME" -c "SELECT COALESCE(EXTRACT(EPOCH FROM now() - max(received_at))::bigint, -1) FROM sync_log")"
  if [ "$MAX_AGE_H" -gt 0 ]; then
    if [ "$age_secs" -lt 0 ]; then
      problems+=("sync_log has no received_at")
    elif [ "$age_secs" -gt $((MAX_AGE_H * 3600)) ]; then
      problems+=("newest sync_log row is $((age_secs / 3600))h old (limit ${MAX_AGE_H}h): the backup is stale")
    fi
  fi
fi

if [ "${#problems[@]}" -gt 0 ]; then
  fail "$(IFS='; '; echo "${problems[*]}")"
fi

tables="$(wc -l <"$report" | tr -d ' ')"
summary="OK: $tables tables, restore took ${restore_secs}s"
[ -n "$age_secs" ] && [ "$age_secs" -ge 0 ] && summary="$summary, newest event $((age_secs / 60)) min before the drill"
log "$summary"

if install -d -m 0750 "$REPORT_DIR" 2>/dev/null; then
  cp "$report" "$REPORT_DIR/rowcounts-$MODE-$(date -u +%Y%m%dT%H%M%SZ).tsv" || true
fi
if [ -d "$STATUS_DIR" ]; then
  date +%s >"$STATUS_DIR/.restore_drill.tmp" && chmod 0644 "$STATUS_DIR/.restore_drill.tmp" &&
    mv "$STATUS_DIR/.restore_drill.tmp" "$STATUS_DIR/restore_drill.last_success" || true
fi
notify "$summary"
