#!/usr/bin/env bash
# Runs on the laptop and touches no box, no AWS account and no coordinator: scripts/crabbox/person-limit.test.sh
#
# Tests the limit on boxes per person (lib.sh: person_boxes, person_box_count, require_room_for_person,
# and up.sh calling it). `aws`, `crabbox`, `tailscale` and `caffeinate` are stubs on PATH:
#   STUB_BOXES    what `aws ec2 describe-instances` prints: the boxes running in the account
#   STUB_LEASES   the coordinator's live records, as `crabbox list --json` prints them in managed mode
#   STUB_WHOAMI_ERR, STUB_WHOAMI_RC, STUB_LIST_ERR   make `crabbox whoami` or `crabbox list` fail
#   STUB_WHOAMI   what `crabbox whoami --json` prints, when not the signed-in person github:1001
# `crabbox warmup` always fails in the stub, so an up.sh that gets as far as leasing stops there; the
# log of crabbox calls says whether it did.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
work=$(mktemp -d "${TMPDIR:-/tmp}/person-limit.XXXXXX")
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
  list)
    # In the laptop's own mode (registered) the real `crabbox list` prints the account's instances,
    # which carry no owner. Only managed mode asks the coordinator.
    [ "${CRABBOX_COORDINATOR_MODE:-}" = managed ] || { echo '[{"name":"crabbox-mine-a","labels":{"slug":"mine-a"}}]'; exit 0; }
    [ -z "${STUB_LIST_ERR:-}" ] || { echo "$STUB_LIST_ERR" >&2; exit 1; }
    printf '%s\n' "${STUB_LEASES:-[]}" ;;
  *) echo "stub crabbox: $1 fails" >&2; exit 1 ;;
esac
STUB
printf '#!/bin/sh\necho %s\n' "'{\"BackendState\":\"Running\",\"Self\":{\"DNSName\":\"laptop.tailnet.oxy.tech.\"}}'" >"$work/bin/tailscale"
printf '#!/bin/sh\nexit 0\n' >"$work/bin/caffeinate"
chmod +x "$work/bin/"*
export PATH=$work/bin:$PATH STUB_CRABBOX_LOG=$work/crabbox.log AWS_PROFILE=stub-profile
unset CRABBOX_MAX_BOXES_PER_PERSON CRABBOX_MAX_BOXES CRABBOX_COORDINATOR_MODE
default_limit=$(bash -c '. scripts/crabbox/lib.sh && echo "$CRABBOX_MAX_BOXES_PER_PERSON"')
# Every case below is written against a limit of 1 per person and 4 in the account, whatever lib.sh's
# defaults are.
export CRABBOX_MAX_BOXES_PER_PERSON=1 CRABBOX_MAX_BOXES=4

lease() { printf '{"id":"cbx_%s","slug":"%s","owner":"%s","org":"oxy-hq","state":"active","lifecycle":"registered"}' "$1" "$1" "$2"; }
me=github:1001 other=github:2002
box() { printf '%s\tm9gd.2xlarge\t2026-12-04T00:00:00+00:00\n' "$1"; }
not_signed_in='whoami requires a configured coordinator'
unauthorized='coordinator GET /v1/whoami: http 401: {"error":"unauthorized"}'
unreachable='Get "https://crabbox.ops.oxy.tech/v1/whoami": dial tcp: connect: connection refused'

# --- person_box_count ------------------------------------------------------------------------------
# shellcheck source=scripts/crabbox/lib.sh
. "$here/lib.sh"
count() { local rc=0 out; out=$(person_box_count "$STUB_BOXES" 2>/dev/null) || rc=$?; echo "$rc:$out"; }
export STUB_BOXES STUB_LEASES
STUB_BOXES="$(box mine-a)"$'\n'"$(box theirs-a)"

STUB_LEASES='[]'
check "lib.sh's default limit is 4 per person" 4 "$default_limit"
check "no record: 0 boxes" "0:0" "$(count)"
STUB_LEASES="[$(lease mine-a "$me")]"
check "a record whose box runs: 1 box" "0:1" "$(count)"
STUB_LEASES="[$(lease mine-gone "$me")]"
check "a record whose box is gone is not counted" "0:0" "$(count)"
STUB_LEASES="[$(lease mine-a "$me"),$(lease mine-a "$me"),$(lease mine-gone "$me")]"
check "two records of one slug are one box" "0:1" "$(count)"
STUB_LEASES="[$(lease mine-a "$me"),$(lease theirs-a "$other")]"
check "another person's box is not counted (an admin is answered with everyone's records)" "0:1" "$(count)"
check "the slugs, one per line" "mine-a" "$(person_boxes "$STUB_BOXES")"
STUB_BOXES="$(box mine-a)"$'\n'"$(box mine-b)" STUB_LEASES="[$(lease mine-a "$me"),$(lease mine-b "$me")]"
check "two boxes" "0:2" "$(count)"
check "no coordinator in the config: not signed in (2)" "2:" "$(STUB_WHOAMI_ERR=$not_signed_in STUB_WHOAMI_RC=2 count)"
check "the coordinator answers 401: not signed in (2)" "2:" "$(STUB_WHOAMI_ERR=$unauthorized count)"
check "the coordinator is unreachable: a failure (1)" "1:" "$(STUB_WHOAMI_ERR=$unreachable count)"
check "the list fails: a failure (1)" "1:" "$(STUB_LIST_ERR='coordinator GET /v1/leases: http 500: {"error":"internal"}' count)"
check "the list is not JSON: a failure (1)" "1:" "$(STUB_LEASES='<html>bad gateway</html>' count)"
check "whoami names no owner: a failure (1), not 0 boxes" "1:" "$(STUB_WHOAMI='{"auth":"github"}' count)"

# --- up.sh ------------------------------------------------------------------------------------------
# up <slug>: run the real up.sh. Prints its exit code, whether it went on to lease (`crabbox warmup`),
# and whether it asked the coordinator. Its output is left in $work/up.out.
cd "$here"
up() {
  local rc=0
  : >"$STUB_CRABBOX_LOG"
  CRABBOX_CACHE=none bash "$here/up.sh" --no-app "$1" >"$work/up.out" 2>&1 || rc=$?
  echo "exit=$rc leased=$(grep -c '^crabbox warmup' "$STUB_CRABBOX_LOG" || true) asked=$(grep -c '^crabbox whoami' "$STUB_CRABBOX_LOG" || true)"
}

STUB_BOXES="$(box mine-a)"$'\n'"$(box theirs-a)" STUB_LEASES="[$(lease mine-a "$me"),$(lease theirs-a "$other")]"
check "at the limit: refused, nothing leased" "exit=1 leased=0 asked=1" "$(up mine-new)"
out=$(cat "$work/up.out")
has "the refusal gives the count and the limit" "$out" "Crabbox boxes you run: 1. The limit is 1 per person."
has "the refusal names the person's box" "$out" $'\nmine-a\n'
has "the refusal says how to free one" "$out" "scripts/crabbox/down.sh <slug>"
check "the refusal names nobody else's box" no "$(case "$out" in *theirs-a*) echo yes ;; *) echo no ;; esac)"

check "the same slug again: no check, as it has a box" "exit=1 leased=0 asked=0" "$(up mine-a)"
has "an existing box goes on to the reachability check" "$(cat "$work/up.out")" "does not answer on the private network"

check "limit 2, one box: leases" "exit=1 leased=1 asked=1" "$(CRABBOX_MAX_BOXES_PER_PERSON=2 up mine-new)"
check "limit 0: no check" "exit=1 leased=1 asked=0" "$(CRABBOX_MAX_BOXES_PER_PERSON=0 up mine-new)"

STUB_LEASES="[$(lease theirs-a "$other")]"
check "under the limit: leases" "exit=1 leased=1 asked=1" "$(up mine-new)"
STUB_LEASES="[$(lease mine-gone "$me"),$(lease theirs-a "$other")]"
check "only a record whose box is gone: leases" "exit=1 leased=1 asked=1" "$(up mine-new)"

check "not signed in: refused, nothing leased" "exit=1 leased=0 asked=1" "$(STUB_WHOAMI_ERR=$not_signed_in STUB_WHOAMI_RC=2 up mine-new)"
has "not signed in: the one command to run" "$(cat "$work/up.out")" "scripts/crabbox/coordinator-login.sh"
check "an expired sign-in: refused, nothing leased" "exit=1 leased=0 asked=1" "$(STUB_WHOAMI_ERR=$unauthorized up mine-new)"

check "the coordinator is unreachable: leases" "exit=1 leased=1 asked=1" "$(STUB_WHOAMI_ERR=$unreachable up mine-new)"
out=$(cat "$work/up.out")
has "the coordinator is unreachable: a NOTE" "$out" "NOTE: the Crabbox coordinator could not be asked"
has "the coordinator is unreachable: its error is shown" "$out" "connection refused"
check "the coordinator answers with an error: leases" "exit=1 leased=1 asked=1" "$(STUB_LIST_ERR='coordinator GET /v1/leases: http 503: unavailable' up mine-new)"
has "the coordinator answers with an error: a NOTE" "$(cat "$work/up.out")" "NOTE: the Crabbox coordinator could not be asked"

STUB_BOXES="$(box a)"$'\n'"$(box b)"$'\n'"$(box c)"$'\n'"$(box d)" STUB_LEASES='[]'
check "the account is full: refused before the coordinator is asked" "exit=1 leased=0 asked=0" "$(up mine-new)"

if [ "$fails" = 0 ]; then echo "all passed"; else echo "$fails failed"; exit 1; fi
