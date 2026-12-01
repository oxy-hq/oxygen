#!/usr/bin/env bash
# Lives in scripts/crabbox/. Runs on the box, from the repo root. The edit loop in one run:
#   crabbox run --id <slug> --no-hydrate --shell 'scripts/crabbox/rebuild-app.sh'
#   crabbox run --id <slug> --no-hydrate --shell 'scripts/crabbox/rebuild-app.sh --web'   (web-app/ changed too)
# One run and not three (build, stop, start), because every `crabbox run` costs 15 to 20 s on top of its command.
# The backend keeps serving the old binary while the build runs, and a failed build leaves it running.
# Postgres and its data are kept. No credentials.
set -euo pipefail
cd "$(pwd -P)"

web=0
case "${1:-}" in
  "") ;;
  --web) web=1 ;;
  *) echo "usage: rebuild-app.sh [--web]" >&2; exit 2 ;;
esac

start=$SECONDS
if [ "$web" = 1 ]; then
  scripts/crabbox/build-app.sh
else
  scripts/crabbox/cargo.sh build -p oxy-server
fi
build=$((SECONDS - start))

# Restart only when the backend runs another file than the one just built. Cargo replaces target/debug/oxy
# when it links a new binary, so a running backend then holds the old file; -ef compares device and inode.
start=$SECONDS
pid=$(cat .oxy-dev/backend.pid 2>/dev/null || true)
if [ -n "$pid" ] && [ "/proc/$pid/exe" -ef target/debug/oxy ]; then
  echo "the backend (pid $pid) already runs this binary; not restarting it"
else
  scripts/crabbox/stop-app.sh --keep-postgres
fi
# Starts the backend unless it is running, waits for /api/ready and seeds (safe to repeat).
scripts/crabbox/run-app.sh
echo "rebuild-app: build ${build}s, restart $((SECONDS - start))s"
