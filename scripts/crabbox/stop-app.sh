#!/usr/bin/env bash
# Lives in scripts/crabbox/. Runs on the box via `crabbox run --script`.
# Stop the backend and remove the Postgres container. Tolerant of either being absent.
set -euo pipefail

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
sudo docker rm -f oxy-postgres >/dev/null 2>&1 && echo "removed oxy-postgres" || echo "oxy-postgres absent"
