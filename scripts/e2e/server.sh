#!/usr/bin/env bash
# Starts / stops the Go server for the desktop <-> server end-to-end tests (CI job `e2e`, docs/SYNC_PROTOCOL.md).
# The Rust e2e test calls `server.sh stop` / `server.sh start` itself for the offline scenario.
#
# Needs: E2E_SERVER_BIN (built `cmd/server` binary), E2E_SERVER_LOG, E2E_SERVER_PIDFILE, PORT, plus the server's own
# environment (DATABASE_URL, SYNC_TOKEN, LICENSE_SIGNING_KEY, LICENSE_STORE_PATH, WEB_ALLOWED_ORIGINS, ...).
set -euo pipefail

health="http://127.0.0.1:${PORT:?PORT is not set}/health"

case "${1:-}" in
  start)
    nohup "${E2E_SERVER_BIN:?}" >>"${E2E_SERVER_LOG:?}" 2>&1 </dev/null &
    echo $! >"${E2E_SERVER_PIDFILE:?}"
    for _ in $(seq 1 120); do
      if curl -fsS "$health" >/dev/null 2>&1; then
        echo "server is up (pid $(cat "$E2E_SERVER_PIDFILE"))"
        exit 0
      fi
      if ! kill -0 "$(cat "$E2E_SERVER_PIDFILE")" 2>/dev/null; then
        echo "server exited during start-up" >&2
        tail -n 80 "$E2E_SERVER_LOG" >&2 || true
        exit 1
      fi
      sleep 0.5
    done
    echo "server did not become healthy in 60 s" >&2
    tail -n 80 "$E2E_SERVER_LOG" >&2 || true
    exit 1
    ;;
  stop)
    if [ -f "${E2E_SERVER_PIDFILE:?}" ]; then
      pid="$(cat "$E2E_SERVER_PIDFILE")"
      kill "$pid" 2>/dev/null || true
      for _ in $(seq 1 40); do
        kill -0 "$pid" 2>/dev/null || break
        sleep 0.25
      done
      kill -9 "$pid" 2>/dev/null || true
      rm -f "$E2E_SERVER_PIDFILE"
    fi
    for _ in $(seq 1 40); do
      if ! curl -fsS "$health" >/dev/null 2>&1; then
        echo "server is down"
        exit 0
      fi
      sleep 0.25
    done
    echo "server still answers after stop" >&2
    exit 1
    ;;
  *)
    echo "usage: $0 start|stop" >&2
    exit 2
    ;;
esac
