#!/usr/bin/env bash
# Runs on the laptop and touches no box: scripts/crabbox/down.test.sh
#
# Tests how down.sh reads its first argument: -h and --help print the usage, any other argument starting with
# - is refused, and only a slug reaches Crabbox. `crabbox` is a stub on PATH that logs each call to $STUB_LOG.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
work=$(mktemp -d "${TMPDIR:-/tmp}/down-test.XXXXXX")
trap 'rm -rf "$work"' EXIT
fails=0
check() { # <name> <expected> <actual>
  if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: expected [$2], got [$3]"; fails=$((fails + 1)); fi
}

mkdir -p "$work/bin"
cat >"$work/bin/crabbox" <<'STUB'
#!/usr/bin/env bash
echo "$*" >>"$STUB_LOG"
STUB
chmod +x "$work/bin/crabbox"
export STUB_LOG="$work/calls"
export PATH="$work/bin:$PATH"
unset AWS_PROFILE
usage="usage: down.sh <slug>"

run() { # <down.sh arguments>: prints the exit code; output goes to $work/out and $work/err
  local rc=0
  : >"$STUB_LOG"
  "$here/down.sh" "$@" >"$work/out" 2>"$work/err" || rc=$?
  echo "$rc"
}

for flag in -h --help; do
  check "$flag without AWS_PROFILE: exits 0" 0 "$(run "$flag")"
  check "$flag: usage on stdout" "$usage" "$(cat "$work/out")"
  check "$flag: nothing on stderr" "" "$(cat "$work/err")"
  check "$flag: crabbox not called" "" "$(cat "$STUB_LOG")"
done

# With AWS_PROFILE set, so only the argument check stands between the flag and crabbox.
for flag in --hlep -x - --; do
  check "$flag: exits 2" 2 "$(AWS_PROFILE=stub run "$flag")"
  check "$flag: nothing on stdout" "" "$(cat "$work/out")"
  check "$flag: usage on stderr" "$usage" "$(cat "$work/err")"
  check "$flag: crabbox not called" "" "$(cat "$STUB_LOG")"
done

check "no argument: exits 1" 1 "$(AWS_PROFILE=stub run)"
check "no argument: usage on stderr" 1 "$(grep -c "$usage" "$work/err")"
check "no argument: crabbox not called" "" "$(cat "$STUB_LOG")"

check "slug without AWS_PROFILE: exits 1" 1 "$(run foo)"
check "slug without AWS_PROFILE: says so" 1 "$(grep -c 'AWS_PROFILE is not set' "$work/err")"
check "slug without AWS_PROFILE: crabbox not called" "" "$(cat "$STUB_LOG")"

check "slug: exits 0" 0 "$(AWS_PROFILE=stub run foo)"
check "slug: stops the box, then cleans up" "stop --provider aws --id foo
cleanup --provider aws" "$(cat "$STUB_LOG")"

if [ "$fails" = 0 ]; then echo "all passed"; else echo "$fails failed"; exit 1; fi
