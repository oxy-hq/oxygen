#!/usr/bin/env bash
# Runs on the laptop. Lease a box and bring the app up on it. Usage: up.sh <slug>
# Steps: warmup, setup-box, seed-cargo-git, build-app, run-app. Cold start is about 13 minutes.
set -euo pipefail
slug=${1:?usage: up.sh <slug>}
[ -n "${AWS_PROFILE:-}" ] || { echo "AWS_PROFILE is not set. Run: export AWS_PROFILE=oxy-playground" >&2; exit 1; }
cd "$(git rev-parse --show-toplevel)"

stop_cmd="AWS_PROFILE=$AWS_PROFILE scripts/crabbox/down.sh $slug"
on_exit() {
  local rc=$?
  [ "$rc" = 0 ] || echo "FAILED. The box may still be running. Stop it with: $stop_cmd" >&2
}
trap on_exit EXIT

step() {
  local name=$1
  shift
  local start=$SECONDS
  echo "==> $name"
  "$@"
  echo "<== $name took $((SECONDS - start))s"
}

if crabbox run --id "$slug" --no-hydrate --no-sync --shell true >/dev/null 2>&1; then
  echo "lease $slug already exists, skipping warmup"
else
  step warmup crabbox warmup --provider aws --slug "$slug"
fi
step setup-box crabbox run --id "$slug" --no-hydrate --script scripts/crabbox/setup-box.sh
step seed-cargo-git scripts/crabbox/seed-cargo-git.sh "$slug"
step build-app crabbox run --id "$slug" --no-hydrate --no-sync --script scripts/crabbox/build-app.sh
step run-app crabbox run --id "$slug" --no-hydrate --no-sync --script scripts/crabbox/run-app.sh

echo "Total ${SECONDS}s."
echo "View it:  crabbox tunnel --id $slug --local-port 3000 3000"
echo "          then open http://127.0.0.1:3000/dev-login?as=staff"
echo "Stop it:  $stop_cmd"
