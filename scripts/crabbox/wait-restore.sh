#!/usr/bin/env bash
# Lives in scripts/crabbox/. Runs on the box. Waits for the background restore that prepare-workdir.sh
# started, and fails if it failed. Does nothing on a box where no restore was started.
set -euo pipefail
RESTORE=/tmp/crabbox-restore
[ -f "$RESTORE.pid" ] || exit 0
waited=0
while [ ! -f "$RESTORE.status" ] && kill -0 "$(cat "$RESTORE.pid")" 2>/dev/null; do
  sleep 1
  waited=$((waited + 1))
done
[ "$waited" = 0 ] || echo "waited ${waited}s for the build cache restore"
if [ "$(cat "$RESTORE.status" 2>/dev/null)" != ok ]; then
  echo "The build cache restore failed. A partly restored target/ is not safe to build on." >&2
  tail -n 20 "$RESTORE.log" >&2 || true
  echo "Stop this lease and start again; CRABBOX_CACHE=none scripts/crabbox/up.sh <slug> builds without the cache." >&2
  exit 1
fi
if [ ! -f "$RESTORE.reported" ]; then
  cat "$RESTORE.log"
  touch "$RESTORE.reported"
fi
