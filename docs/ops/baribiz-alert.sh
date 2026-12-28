#!/usr/bin/env bash
# baribiz-alert.sh <unit> — Telegram message with the last log lines of a failed unit.
# Called by baribiz-alert@.service (OnFailure=). Settings in /etc/baribiz/alert.env (root, 0600):
#   ALERT_TELEGRAM_BOT_TOKEN=CHANGE-ME-bot-token
#   ALERT_TELEGRAM_CHAT_ID=CHANGE-ME-chat-id
# Without them the failure is only in the journal (systemctl --failed), so configure them.
set -euo pipefail

unit="${1:?usage: baribiz-alert.sh <unit>}"
ENV_FILE="${ALERT_ENV_FILE:-/etc/baribiz/alert.env}"
if [ -r "$ENV_FILE" ]; then
  set -a
  # shellcheck disable=SC1090
  . "$ENV_FILE"
  set +a
fi
if [ -z "${ALERT_TELEGRAM_BOT_TOKEN:-}" ] || [ -z "${ALERT_TELEGRAM_CHAT_ID:-}" ]; then
  echo "baribiz-alert: $unit failed, but ALERT_TELEGRAM_* is not set in $ENV_FILE" >&2
  exit 1
fi

# The last lines of the unit's own log; S3 keys are never printed by the scripts, so this is safe to send.
tail_log="$(journalctl -u "$unit" -n 15 --no-pager -o cat 2>/dev/null | tail -c 3000 || true)"
text="$(printf 'BariBiz %s: %s FAILED\n\n%s' "$(hostname)" "$unit" "$tail_log")"

# The token goes through curl's stdin config so it never shows up in the process list.
printf 'url = "https://api.telegram.org/bot%s/sendMessage"\n' "$ALERT_TELEGRAM_BOT_TOKEN" |
  curl -fsS --max-time 20 -K - --data-urlencode "chat_id=$ALERT_TELEGRAM_CHAT_ID" --data-urlencode "text=$text" >/dev/null
