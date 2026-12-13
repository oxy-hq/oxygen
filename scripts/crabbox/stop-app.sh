#!/usr/bin/env bash
# Lives in scripts/crabbox/. Runs on the box via `crabbox run --script`.
# Stop the backend and remove the Postgres and Airhouse containers (their volumes stay). Tolerant of either being absent.
#   --keep-postgres   stop the backend only (rebuild-app.sh, between two builds)
set -euo pipefail
keep_postgres=0
case "${1:-}" in
  "") ;;
  --keep-postgres) keep_postgres=1 ;;
  *) echo "usage: stop-app.sh [--keep-postgres]" >&2; exit 2 ;;
esac

if [ -f .oxy-dev/backend.pid ]; then
  pid=$(cat .oxy-dev/backend.pid)
  if kill -0 "$pid" 2>/dev/null; then
    kill "$pid" || true
    for _ in $(seq 1 20); do kill -0 "$pid" 2>/dev/null || break; sleep 0.5; done
    kill -0 "$pid" 2>/dev/null && kill -9 "$pid" || true
    echo "stopped backend pid $pid"
  else
    echo "backend pid $pid not running"
  fi
  rm -f .oxy-dev/backend.pid
else
  echo "no backend pid file"
fi
[ "$keep_postgres" = 0 ] || exit 0
sudo docker rm -f oxy-airhouse-dp oxy-airhouse-cp oxy-airhouse-minio >/dev/null 2>&1 || true
sudo docker rm -f oxy-postgres >/dev/null 2>&1 && echo "removed oxy-postgres" || echo "oxy-postgres absent"
