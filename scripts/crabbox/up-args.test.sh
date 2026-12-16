#!/usr/bin/env bash
# Runs on the laptop and touches no box: scripts/crabbox/up-args.test.sh
#
# Tests how up.sh reads its arguments: -h and --help anywhere, after the slug too, print the help and lease
# nothing, and an unknown option, a missing slug or anything else after the slug prints the usage on stderr,
# exits 2 and leases nothing. `aws`, `crabbox` and `tailscale` are stubs on PATH; up.sh and lib.sh are the real ones. The first case shows the
# stubs let a lease through, so "leased nothing" in the others is up.sh's doing.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
work=$(mktemp -d "${TMPDIR:-/tmp}/up-args.XXXXXX")
trap 'rm -rf "$work"' EXIT
fails=0
check() { # <name> <expected> <actual>
  if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: expected [$2], got [$3]"; fails=$((fails + 1)); fi
}
contains() { # <name> <text> <needle>
  case $2 in *"$3"*) echo "ok   $1" ;; *) echo "FAIL $1: [$3] not in [$2]"; fails=$((fails + 1)) ;; esac
}

mkdir -p "$work/bin"
# aws: no box runs, nothing is in SSM. Enough for up.sh to reach `crabbox warmup`.
cat >"$work/bin/aws" <<'STUB'
#!/usr/bin/env bash
case "$1.$2" in
  ssm.get-parameter) echo tskey-stub ;;
esac
exit 0
STUB
# tailscale: signed in to the company's private network.
cat >"$work/bin/tailscale" <<'STUB'
#!/usr/bin/env bash
[ "$1" != status ] || echo '{"BackendState":"Running","Self":{"DNSName":"laptop.tailnet.oxy.tech."}}'
exit 0
STUB
# crabbox: logs every call. `warmup` leases; any other command fails, which ends up.sh right after the lease.
cat >"$work/bin/crabbox" <<'STUB'
#!/usr/bin/env bash
echo "crabbox $*" >>"$STUB_CRABBOX_LOG"
if [ "$1" = warmup ]; then
  echo "leased cbx_stub slug=stub-slug provider=aws"
  exit 0
fi
exit 1
STUB
chmod +x "$work/bin/aws" "$work/bin/tailscale" "$work/bin/crabbox"
export PATH=$work/bin:$PATH STUB_CRABBOX_LOG=$work/crabbox.log AWS_PROFILE=test CRABBOX_CACHE=none
unset CRABBOX_SIZE CRABBOX_SERVER_TYPES

cd "$here/../.."
up() { # <up.sh arguments>: the exit code, stdout and stderr of up.sh
  : >"$STUB_CRABBOX_LOG"
  rc=0
  out=$(scripts/crabbox/up.sh "$@" 2>"$work/stderr") || rc=$?
  err=$(cat "$work/stderr")
}
leased() { if grep -q '^crabbox warmup' "$STUB_CRABBOX_LOG"; then echo yes; else echo no; fi; }

# --- the stubs let a lease through ---------------------------------------------------------------------
up --no-app s1
check "up.sh --no-app s1 leases (the stubs allow it)" yes "$(leased)"
up --no-app --airhouse --size=large s1
check "every option up.sh takes, before the slug, still leases" yes "$(leased)"

# --- help ----------------------------------------------------------------------------------------------
for flag in --help -h; do
  up "$flag"
  check "$flag exits 0" 0 "$rc"
  contains "  and prints the help on stdout" "$out" "Lease a box and bring the app up on it."
  check "  and leases nothing" no "$(leased)"
done
help_anywhere() { # <name> <up.sh arguments>
  local name=$1
  shift
  up "$@"
  check "$name exits 0" 0 "$rc"
  contains "  and prints the help on stdout" "$out" "Lease a box and bring the app up on it."
  check "  and prints nothing on stderr" "" "$err"
  check "  and leases nothing" no "$(leased)"
}
help_anywhere "--help after another option" --no-app --help
help_anywhere "--help after the slug" s1 --help
help_anywhere "-h after the slug" s1 -h
help_anywhere "--help after options and the slug" --no-app --size large s1 --help
help_anywhere "--help on a line that would be refused" --bogus --help
help_anywhere "--help after a second word" s1 s2 --help
help_anywhere "--help after --sizes" --sizes --help
help_anywhere "--help in place of the --size value" --size --help

# --- refused -------------------------------------------------------------------------------------------
refused() { # <name> <reason on stderr> <up.sh arguments>
  local name=$1 reason=$2
  shift 2
  up "$@"
  check "$name exits 2" 2 "$rc"
  contains "  and says why on stderr" "$err" "$reason"
  contains "  and prints the usage on stderr" "$err" "usage: up.sh [--size <name>] [--no-app] [--airhouse] <slug>"
  check "  and prints nothing on stdout" "" "$out"
  check "  and leases nothing" no "$(leased)"
}
refused "an unknown option" "unknown option --bogus" --bogus s1
refused "an unknown option after a known one" "unknown option --bogus" --no-app --bogus s1
refused "an unknown option after the slug" "nothing may follow the slug, got: --bogus" s1 --bogus
refused "a known option after the slug" "nothing may follow the slug, got: --no-app" s1 --no-app
refused "a second word after the slug" "nothing may follow the slug, got: s2" s1 s2
refused "no slug" "no slug given"
refused "no slug after the options" "no slug given" --no-app

[ "$fails" = 0 ] || { echo "$fails failed"; exit 1; }
echo "all passed"
