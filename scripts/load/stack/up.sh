#!/usr/bin/env bash
# Boot the load environment (compose.yml beside this) from a published image, seed it,
# and print where it answers. internal-docs/load-testing.md, "The load environment".
#
#   scripts/load/stack/up.sh <image>     e.g. ghcr.io/oxy-hq/oxygen:main-1a2b3c4, or :main-latest
#   scripts/load/stack/up.sh down        stop it and drop its volumes, logs kept
#
# Order matters and is the chart's: Airhouse and Postgres, then `oxy migrate` (the
# pre-upgrade hook), then the fleet, then the seed. A seed started against a server that
# is still migrating writes into a schema that is not there yet (showcase-boot.sh).
#
# The seed is dev tooling the release build leaves out, so it runs from the image's
# `-devtools` twin (same commit, public-release.yaml build-devtools-image), named by the
# OXY_IMAGE_TAG the image under test carries, never by a rolling tag. The release image
# serves. No fallback: an unseeded target measures nothing.
#
# Writes BASE_URL and LOAD_IMAGE_TAG to $GITHUB_ENV when there is one.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
TMP="${RUNNER_TEMP:-${TMPDIR:-/tmp}}"
TMP="${TMP%/}"
export LOAD_STATE_DIR="${LOAD_STATE_DIR:-$TMP/oxy-load-state}"
export LOAD_EXAMPLES="${LOAD_EXAMPLES:-$ROOT/examples}"
export LOAD_PORT="${LOAD_PORT:-3080}"
export LOAD_STAFF="${LOAD_STAFF:-load-staff@oxy.test}"
LOG_DIR="${LOAD_LOG_DIR:-$TMP/oxy-load-logs}"
COMPOSE=(docker compose -f "$HERE/compose.yml")
FLEET=(ide serve-1 serve-2 worker lb)
mkdir -p "$LOG_DIR"

if [[ "${1:-}" == down ]]; then
  export OXY_IMAGE="${OXY_IMAGE:-unused}"
  for s in "${FLEET[@]}"; do "${COMPOSE[@]}" logs --no-color "$s" >"$LOG_DIR/$s.log" 2>&1 || true; done
  "${COMPOSE[@]}" down -v --remove-orphans >/dev/null 2>&1 || true
  echo "stopped; logs in $LOG_DIR"
  exit 0
fi

export OXY_IMAGE="${1:?usage: up.sh <image> | down}"
phase() { echo "==> $1 (${SECONDS}s)"; }

wait_for() { # wait_for <url> <label> <tries>
  local exited
  for _ in $(seq 1 "${3:-100}"); do
    curl -sf --max-time 3 "$1" >/dev/null && { echo "$2 answers after ${SECONDS}s"; return 0; }
    # A node that refused to boot (it says why on its way out) will never answer: stop
    # waiting for it.
    exited=$("${COMPOSE[@]}" ps -a --status exited --format '{{.Service}}' 2>/dev/null | grep -xE "$(IFS='|'; echo "${FLEET[*]}")" || true)
    [[ -n "$exited" ]] && { echo "::error::exited before $2 answered: $exited"; break; }
    sleep 3
  done
  echo "::error::$2 did not answer $1"
  for s in "${FLEET[@]}"; do echo "--- $s"; "${COMPOSE[@]}" logs --no-color --tail 40 "$s" 2>&1 || true; done
  exit 1
}

phase "pull $OXY_IMAGE"
docker pull --quiet "$OXY_IMAGE" >/dev/null
BUILT_AS=$(docker image inspect -f '{{range .Config.Env}}{{println .}}{{end}}' "$OXY_IMAGE" | sed -n 's/^OXY_IMAGE_TAG=//p')
[[ -n "$BUILT_AS" ]] || { echo "::error::$OXY_IMAGE carries no OXY_IMAGE_TAG, so its -devtools twin cannot be named"; exit 1; }
SEED_IMAGE="${OXY_IMAGE%:*}:${BUILT_AS}-devtools"
# The mirror announces a main image when its manifests are made, and the -devtools twin is
# a separate job of the same release run that nothing orders before that: wait for it
# rather than fail a merge's smoke on a race (LOAD_SEED_WAIT_SECS, default 30 minutes).
deadline=$((SECONDS + ${LOAD_SEED_WAIT_SECS:-1800}))
until docker manifest inspect "$SEED_IMAGE" >/dev/null 2>&1; do
  (( SECONDS < deadline )) || { echo "::error::$SEED_IMAGE is missing; without it there is no seed"; exit 1; }
  echo "waiting for $SEED_IMAGE to be published (${SECONDS}s)"
  sleep 30
done
docker pull --quiet "$SEED_IMAGE" >/dev/null
echo "image under test: $BUILT_AS (seeded by $SEED_IMAGE)"

# The state dir is the ide's disk: it starts empty every boot, as a fresh deploy's does.
rm -rf "$LOAD_STATE_DIR" && mkdir -p "$LOAD_STATE_DIR"

phase "postgres, Airhouse, buckets"
# A first `up` can lose a race: an Airhouse init container reaches its Postgres before
# it accepts connections. A second finds it ready (ci.yaml, "Wait for Airhouse").
for attempt in 1 2 3; do
  if "${COMPOSE[@]}" up -d --wait postgres airhouse-cp airhouse-dp airhouse-haproxy >>"$LOG_DIR/infra.log" 2>&1; then break; fi
  [[ $attempt == 3 ]] && { echo "::error::infra did not come up"; tail -n 60 "$LOG_DIR/infra.log"; exit 1; }
  sleep 5
done
"${COMPOSE[@]}" up --exit-code-from buckets buckets >>"$LOG_DIR/infra.log" 2>&1
wait_for http://localhost:8080/healthz Airhouse 40

ONE_SHOT=(docker run --rm --network host
  -v "$LOAD_STATE_DIR:$LOAD_STATE_DIR" -v "$LOAD_EXAMPLES:$LOAD_EXAMPLES" -e "OXY_STATE_DIR=$LOAD_STATE_DIR")
# The fleet's environment, read back from compose so the seed and migrate see exactly it.
while IFS= read -r kv; do ONE_SHOT+=(-e "$kv"); done < <(
  "${COMPOSE[@]}" config --format json | python3 -c '
import json, sys
env = json.load(sys.stdin)["services"]["ide"]["environment"]
for k, v in env.items():
    if k != "OXY_STATE_DIR": print(f"{k}={v}")')

phase "migrate"
"${ONE_SHOT[@]}" "$OXY_IMAGE" oxy migrate >"$LOG_DIR/migrate.log" 2>&1 || { tail -n 40 "$LOG_DIR/migrate.log"; exit 1; }

phase "fleet: ${FLEET[*]}"
"${COMPOSE[@]}" up -d "${FLEET[@]}" >>"$LOG_DIR/infra.log" 2>&1
wait_for http://127.0.0.1:3300/api/ready ide
wait_for http://127.0.0.1:3100/api/ready serve-1
wait_for http://127.0.0.1:3200/api/ready serve-2
wait_for "http://127.0.0.1:$LOAD_PORT/api/ready" lb

phase "seed"
"${ONE_SHOT[@]}" "$SEED_IMAGE" oxy dev seed --workspace-path "$LOAD_EXAMPLES" >"$LOG_DIR/seed.log" 2>&1 \
  || { tail -n 60 "$LOG_DIR/seed.log"; exit 1; }
# The seed's app step warns and moves on when it fails (load-testing.md, "When a smoke run
# fails"), so check the app the journeys need is served by a replica, through the lb.
token=$(curl -sS --fail-with-body "http://127.0.0.1:$LOAD_PORT/api/auth/dev-login?email=$LOAD_STAFF" | python3 -c 'import json,sys;print(json.load(sys.stdin)["token"])')
code=$(curl -s -o /dev/null -w '%{http_code}' -H "authorization: Bearer $token" \
  "http://127.0.0.1:$LOAD_PORT/customer-apps/local/oxy-starter/")
[[ "$code" == 200 ]] || { echo "::error::local/oxy-starter answered $code through the lb"; tail -n 60 "$LOG_DIR/seed.log"; exit 1; }

docker image inspect -f '{{.Id}}' "$OXY_IMAGE" >"$LOG_DIR/image-id"
{
  echo "BASE_URL=http://127.0.0.1:$LOAD_PORT"
  echo "LOAD_IMAGE_TAG=$BUILT_AS"
  echo "LOAD_EMAIL=$LOAD_STAFF"
} >>"${GITHUB_ENV:-/dev/null}"
phase "ready: http://127.0.0.1:$LOAD_PORT ($BUILT_AS)"
