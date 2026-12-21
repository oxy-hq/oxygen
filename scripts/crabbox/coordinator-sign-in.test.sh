#!/usr/bin/env bash
# Runs on the laptop and touches no box, no AWS account and no coordinator: scripts/crabbox/coordinator-sign-in.test.sh
#
# Tests that up.sh leases a box however many already run, and leases none from a laptop that is not signed
# in to the coordinator (lib.sh: require_coordinator_sign_in). `aws`, `crabbox`, `tailscale` and
# `caffeinate` are stubs on PATH:
#   STUB_BOXES    what `aws ec2 describe-instances` prints: the boxes running in the account
#   STUB_WHOAMI_ERR, STUB_WHOAMI_RC   make `crabbox whoami` fail
#   STUB_WHOAMI   what `crabbox whoami --json` prints, when not the signed-in person github:1001
# `crabbox warmup` always fails in the stub, so an up.sh that gets as far as leasing stops there; the
# log of crabbox calls says whether it did.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
work=$(mktemp -d "${TMPDIR:-/tmp}/coordinator-sign-in.XXXXXX")
trap 'rm -rf "$work"' EXIT
fails=0
check() { # <name> <expected> <actual>
  if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: expected [$2], got [$3]"; fails=$((fails + 1)); fi
}
has() { # <name> <text> <needle>
  case "$2" in *"$3"*) echo "ok   $1" ;; *) echo "FAIL $1: [$3] is not in [$2]"; fails=$((fails + 1)) ;; esac
}

# --- stubs ---------------------------------------------------------------------------------------
mkdir -p "$work/bin"
cat >"$work/bin/aws" <<'STUB'
#!/usr/bin/env bash
case $1.$2 in
  ec2.describe-instances) printf '%s' "${STUB_BOXES:-}" ;;
  ssm.get-parameter) echo stub-key ;;
  *) echo "stub aws: unexpected $1 $2" >&2; exit 2 ;;
esac
STUB
cat >"$work/bin/crabbox" <<'STUB'
#!/usr/bin/env bash
echo "crabbox $*" >>"$STUB_CRABBOX_LOG"
case $1 in
  whoami)
    [ -z "${STUB_WHOAMI_ERR:-}" ] || { echo "$STUB_WHOAMI_ERR" >&2; exit "${STUB_WHOAMI_RC:-1}"; }
    [ -z "${STUB_WHOAMI:-}" ] || { echo "$STUB_WHOAMI"; exit 0; }
    echo '{"admin":true,"auth":"github","org":"oxy-hq","owner":"github:1001","tokenExpiresAt":"2027-01-01T00:00:00.000Z"}' ;;
  *) echo "stub crabbox: $1 fails" >&2; exit 1 ;;
esac
STUB
printf '#!/bin/sh\necho %s\n' "'{\"BackendState\":\"Running\",\"Self\":{\"DNSName\":\"laptop.tailnet.oxy.tech.\"}}'" >"$work/bin/tailscale"
printf '#!/bin/sh\nexit 0\n' >"$work/bin/caffeinate"
chmod +x "$work/bin/"*
export PATH=$work/bin:$PATH STUB_CRABBOX_LOG=$work/crabbox.log AWS_PROFILE=stub-profile
# The caps are gone (2026-12-21). Set to 1, they must change nothing.
export CRABBOX_MAX_BOXES_PER_PERSON=1 CRABBOX_MAX_BOXES=1

box() { printf '%s\tm9gd.2xlarge\t2026-12-04T00:00:00+00:00\n' "$1"; }
not_signed_in='whoami requires a configured coordinator'
unauthorized='coordinator GET /v1/whoami: http 401: {"error":"unauthorized"}'
unreachable='Get "https://crabbox.ops.oxy.tech/v1/whoami": dial tcp: connect: connection refused'

# up <slug>: run the real up.sh. Prints its exit code, whether it went on to lease (`crabbox warmup`),
# and whether it asked the coordinator who is signed in. Its output is left in $work/up.out.
cd "$here"
up() {
  local rc=0
  : >"$STUB_CRABBOX_LOG"
  CRABBOX_CACHE=none bash "$here/up.sh" --no-app "$1" >"$work/up.out" 2>&1 || rc=$?
  echo "exit=$rc leased=$(grep -c '^crabbox warmup' "$STUB_CRABBOX_LOG" || true) asked=$(grep -c '^crabbox whoami' "$STUB_CRABBOX_LOG" || true)"
}
export STUB_BOXES

# --- no cap -----------------------------------------------------------------------------------------
STUB_BOXES=""
check "no box runs: leases" "exit=1 leased=1 asked=1" "$(up mine-new)"
STUB_BOXES=$(for i in $(seq 1 40); do box "mine-$i"; done)
check "40 boxes run: still leases" "exit=1 leased=1 asked=1" "$(up mine-new)"
out=$(cat "$work/up.out")
check "40 boxes run: no word of a limit" no "$(case "$out" in *limit*) echo yes ;; *) echo no ;; esac)"
check "the coordinator's lease list is never read" 0 "$(grep -c '^crabbox list' "$STUB_CRABBOX_LOG" || true)"

check "the same slug again: not asked, as it has a box" "exit=1 leased=0 asked=0" "$(up mine-1)"
has "an existing box goes on to the reachability check" "$(cat "$work/up.out")" "does not answer on the private network"

# --- the sign-in --------------------------------------------------------------------------------------
STUB_BOXES="$(box mine-a)"
check "not signed in: refused, nothing leased" "exit=1 leased=0 asked=1" "$(STUB_WHOAMI_ERR=$not_signed_in STUB_WHOAMI_RC=2 up mine-new)"
out=$(cat "$work/up.out")
has "not signed in: says why" "$out" "not signed in to the Crabbox coordinator"
has "not signed in: the one command to run" "$out" "scripts/crabbox/coordinator-login.sh"
check "an expired sign-in: refused, nothing leased" "exit=1 leased=0 asked=1" "$(STUB_WHOAMI_ERR=$unauthorized up mine-new)"

check "the coordinator is unreachable: leases" "exit=1 leased=1 asked=1" "$(STUB_WHOAMI_ERR=$unreachable up mine-new)"
out=$(cat "$work/up.out")
has "the coordinator is unreachable: a NOTE" "$out" "NOTE: the Crabbox coordinator could not be asked"
has "the coordinator is unreachable: its error is shown" "$out" "connection refused"
check "whoami names no owner: leases" "exit=1 leased=1 asked=1" "$(STUB_WHOAMI='{"auth":"github"}' up mine-new)"
has "whoami names no owner: a NOTE" "$(cat "$work/up.out")" "NOTE: the Crabbox coordinator could not be asked"

if [ "$fails" = 0 ]; then echo "all passed"; else echo "$fails failed"; exit 1; fi
