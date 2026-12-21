#!/usr/bin/env bash
# Runs on the laptop and touches no box: scripts/crabbox/box-sizes.test.sh
#
# Tests how a box size becomes the instance types lease_box tries (lib.sh, "Box sizes"): the default, up.sh
# --size and CRABBOX_SIZE, the error for an unknown size, CRABBOX_SERVER_TYPES winning over both, the line
# up.sh prints before leasing, the fallback to the next type on a capacity error, and the size rjust
# leases for a -shared slug and for any other. `aws`, `crabbox` and `tailscale` are stubs on PATH; up.sh and lib.sh are the real ones.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
work=$(mktemp -d "${TMPDIR:-/tmp}/box-sizes.XXXXXX")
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
# crabbox: logs every call. `warmup` answers a capacity error for each type in STUB_NO_CAPACITY, and leases
# otherwise; any other command fails, which ends up.sh right after the lease.
cat >"$work/bin/crabbox" <<'STUB'
#!/usr/bin/env bash
echo "crabbox $*" >>"$STUB_CRABBOX_LOG"
if [ "$1" = warmup ]; then
  type=""
  while [ "$#" -gt 0 ]; do [ "$1" != --type ] || type=$2; shift; done
  case " ${STUB_NO_CAPACITY:-} " in *" $type "*) echo "InsufficientInstanceCapacity"; exit 1 ;; esac
  echo "leased cbx_stub slug=stub-slug provider=aws"
  exit 0
fi
exit 1
STUB
chmod +x "$work/bin/aws" "$work/bin/tailscale" "$work/bin/crabbox"
export PATH=$work/bin:$PATH STUB_CRABBOX_LOG=$work/crabbox.log AWS_PROFILE=test CRABBOX_CACHE=none
unset CRABBOX_SIZE CRABBOX_SERVER_TYPES

# shellcheck source=scripts/crabbox/lib.sh
. "$here/lib.sh"

# --- the table ---------------------------------------------------------------------------------------
check "the default size is standard" standard "$CRABBOX_DEFAULT_SIZE"
check "standard" "m9gd.2xlarge m8gd.2xlarge" "$(size_types standard)"
check "large" "c9gd.4xlarge m9gd.4xlarge m9gd.2xlarge" "$(size_types large)"
check "small" "m9gd.xlarge m8gd.xlarge" "$(size_types small)"
check "no size, no variable: standard's types" "m9gd.2xlarge m8gd.2xlarge" "$(server_types)"
check "CRABBOX_SIZE=large" "c9gd.4xlarge m9gd.4xlarge m9gd.2xlarge" "$(CRABBOX_SIZE=large server_types)"
check "CRABBOX_SERVER_TYPES wins over CRABBOX_SIZE" "m8gd.2xlarge" "$(CRABBOX_SIZE=large CRABBOX_SERVER_TYPES=m8gd.2xlarge server_types)"
every_type_has_a_spec=yes
for size in $CRABBOX_SIZES; do
  for type in $(size_types "$size"); do [ -n "$(type_spec "$type")" ] || every_type_has_a_spec="no: $type"; done
done
check "every type of every size has vCPUs, memory and a price" yes "$every_type_has_a_spec"
check "the standard line names type, vCPUs, memory and price" \
  "standard: m9gd.2xlarge, 8 vCPU, 32 GiB, about \$0.627 an hour" "$(size_line standard)"
contains "--sizes lists each size" "$(print_sizes)" "large: c9gd.4xlarge, 16 vCPU, 32 GiB"
contains "--sizes marks the default" "$(print_sizes)" "about \$0.627 an hour (default)"

# --- a size asked for on a slug that already has a box ------------------------------------------------
running=$'s1\tm9gd.2xlarge\t2026-12-04T00:00:00+00:00'
contains "a size with other vCPUs than the running box gets a NOTE" "$(CRABBOX_SIZE=large note_size_not_applied s1 "$running")" "NOTE: s1 already has a box (m9gd.2xlarge, 8 vCPU) and keeps it. The size 'large' (16 vCPU)"
check "  no NOTE when the box already is that size" "" "$(CRABBOX_SIZE=standard note_size_not_applied s1 "$running")"
check "  no NOTE on another type with the size's vCPUs" "" "$(CRABBOX_SIZE=large note_size_not_applied s1 $'s1\tm9gd.4xlarge\tx')"
check "  no NOTE when no size was asked for" "" "$(unset CRABBOX_SIZE; note_size_not_applied s1 "$running")"
check "  no NOTE when CRABBOX_SERVER_TYPES names the types" "" "$(CRABBOX_SIZE=large CRABBOX_SERVER_TYPES=m9gd.2xlarge note_size_not_applied s1 "$running")"

# --- up.sh, the real one, against the stubs ----------------------------------------------------------
cd "$here/../.."
up() { # <up.sh arguments>: the exit code and the lines up.sh and the stubs wrote
  : >"$STUB_CRABBOX_LOG"
  rc=0
  out=$(scripts/crabbox/up.sh "$@" 2>&1) || rc=$?
}
types_leased() { sed -n 's/^crabbox warmup .*--type \([^ ]*\).*/\1/p' "$STUB_CRABBOX_LOG" | uniq | tr '\n' ' '; }

up --no-app s1
check "plain up.sh leases the first standard type" "m9gd.2xlarge " "$(types_leased)"
contains "  and prints the size before leasing" "$out" "Box size: standard: m9gd.2xlarge, 8 vCPU, 32 GiB, about \$0.627 an hour. Another: up.sh --size <name>"
up --size large --no-app s1
check "--size large leases c9gd.4xlarge" "c9gd.4xlarge " "$(types_leased)"
up --no-app --size=small s1
check "--size=small leases m9gd.xlarge" "m9gd.xlarge " "$(types_leased)"
CRABBOX_SIZE=large up --no-app s1
check "CRABBOX_SIZE=large leases c9gd.4xlarge" "c9gd.4xlarge " "$(types_leased)"
CRABBOX_SIZE=large up --size small --no-app s1
check "--size wins over CRABBOX_SIZE" "m9gd.xlarge " "$(types_leased)"
CRABBOX_SIZE=large CRABBOX_SERVER_TYPES=m8gd.2xlarge up --no-app s1
check "CRABBOX_SERVER_TYPES wins over CRABBOX_SIZE" "m8gd.2xlarge " "$(types_leased)"
contains "  and up.sh says so" "$out" "Box types from CRABBOX_SERVER_TYPES: m8gd.2xlarge"
STUB_NO_CAPACITY="c9gd.4xlarge m9gd.4xlarge" up --size large --no-app s1
check "no capacity moves to the next type of the size" "c9gd.4xlarge m9gd.4xlarge m9gd.2xlarge " "$(types_leased)"
STUB_NO_CAPACITY="m9gd.2xlarge" up --no-app s1
check "no capacity for standard's first type tries m8gd.2xlarge" "m9gd.2xlarge m8gd.2xlarge " "$(types_leased)"

up --size huge --no-app s1
check "an unknown size is an error" 1 "$rc"
contains "  that lists the valid sizes" "$out" "Unknown size 'huge'. The sizes are: small standard large"
check "  and leases nothing" "" "$(types_leased)"
CRABBOX_SIZE=huge up --no-app s1
check "an unknown CRABBOX_SIZE is an error too" 1 "$rc"
up --sizes
check "--sizes exits 0" 0 "$rc"
check "  and leases nothing" "" "$(types_leased)"
contains "  and prints the table" "$out" "small: m9gd.xlarge, 4 vCPU, 16 GiB"

# --- rjust picks the size by what the box is for ------------------------------------------------------
check "rjust: a -shared slug is large" large "$(rjust_lease_size tester-shared)"
check "rjust: any other slug is the default size" standard "$(rjust_lease_size tester-b2)"
check "rjust: RJUST_SIZE wins for a -shared slug" standard "$(RJUST_SIZE=standard rjust_lease_size tester-shared)"
check "rjust: RJUST_SIZE wins for another slug" large "$(RJUST_SIZE=large rjust_lease_size tester-b2)"
check "rjust: CRABBOX_SIZE does not pick rjust's size" standard "$(CRABBOX_SIZE=large rjust_lease_size tester-b2)"

# The real rjust, to the lease: no box runs (the aws stub lists none), so it calls the real up.sh, whose
# `crabbox warmup` the stub logs. Everything after the lease fails against the stubs, which ends rjust.
rjust() { # <rjust arguments>: the exit code and what rjust and the stubs wrote
  : >"$STUB_CRABBOX_LOG"
  rc=0
  out=$(RJUST_USER=tester RJUST_LEASE_FROM_WORKTREE=1 RJUST_WARM_SEED=0 XDG_CACHE_HOME="$work/cache" \
    "$here/rjust" "$@" 2>&1) || rc=$?
  rm -rf "$work/cache"
}
rjust unit oxy-authn
check "rjust leases <user>-shared large" "c9gd.4xlarge " "$(types_leased)"
contains "  and says the size" "$out" "no box for tester-shared; leasing a large one"
RJUST_SLUG=tester-b2 rjust unit oxy-authn
check "rjust leases a change's own box (RJUST_SLUG) standard" "m9gd.2xlarge " "$(types_leased)"
contains "  and says the size" "$out" "no box for tester-b2; leasing a standard one"
RJUST_SLUG=tester-web RJUST_SIZE=small rjust unit oxy-authn
check "RJUST_SIZE=small leases m9gd.xlarge" "m9gd.xlarge " "$(types_leased)"
RJUST_SIZE=standard rjust unit oxy-authn
check "RJUST_SIZE=standard leases <user>-shared standard" "m9gd.2xlarge " "$(types_leased)"
RJUST_SLUG=tester-b2 CRABBOX_SIZE=large rjust unit oxy-authn
check "CRABBOX_SIZE does not make rjust's box large" "m9gd.2xlarge " "$(types_leased)"
RJUST_SIZE=huge rjust unit oxy-authn
check "an unknown RJUST_SIZE is an error" 1 "$rc"
contains "  that lists the valid sizes" "$out" "Unknown size 'huge'. The sizes are: small standard large"
check "  and leases nothing" "" "$(types_leased)"

[ "$fails" = 0 ] || { echo "$fails failed"; exit 1; }
echo "all passed"
