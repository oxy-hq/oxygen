#!/usr/bin/env bash
# Runs on the laptop and touches no box: scripts/crabbox/stale-name.test.sh
#
# Tests wait_for_stale_name (lib.sh): up.sh waits while the tailnet lists the stopped box crabbox-<slug> as
# offline. `tailscale` is a stub on PATH that prints JSON from $STUB_TS_DIR/status-<n>.json, where <n> is the
# call number; the last file is repeated.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
work=$(mktemp -d "${TMPDIR:-/tmp}/stale-name.XXXXXX")
trap 'rm -rf "$work"' EXIT
fails=0
check() { # <name> <expected> <actual>
  if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: expected [$2], got [$3]"; fails=$((fails + 1)); fi
}
# shellcheck source=scripts/crabbox/lib.sh
. "$here/lib.sh"
export CRABBOX_STALE_NAME_INTERVAL=1 CRABBOX_STALE_NAME_WAIT=2

mkdir -p "$work/bin"
cat >"$work/bin/tailscale" <<'STUB'
#!/usr/bin/env bash
n=$(($(cat "$STUB_TS_DIR/calls" 2>/dev/null || echo 0) + 1))
echo "$n" >"$STUB_TS_DIR/calls"
f=$STUB_TS_DIR/status-$n.json
[ -f "$f" ] || f=$(find "$STUB_TS_DIR" -name 'status-*.json' | sort | tail -1)
cat "$f"
STUB
chmod +x "$work/bin/tailscale"
# A PATH with the stub and the system tools, but no tailscale from the laptop.
base_path="$work/bin:/usr/bin:/bin:/opt/homebrew/bin"

peer() { # <host> <online true|false>
  printf '{"Peer":{"k1":{"HostName":"%s","DNSName":"%s.tailnet.oxy.tech.","Online":%s}}}' "$1" "$1" "$2"
}
scenario() { # <name>; later statuses are written by the caller as status-<n>.json
  export STUB_TS_DIR="$work/$1"
  rm -rf "$STUB_TS_DIR"
  mkdir -p "$STUB_TS_DIR"
}
run() { # <slug>: prints the exit code; output goes to $work/out
  local rc=0
  PATH=$base_path wait_for_stale_name "$1" >"$work/out" 2>&1 || rc=$?
  echo "$rc"
}
calls() { cat "$STUB_TS_DIR/calls" 2>/dev/null || echo 0; }

scenario none
echo '{"Peer":{}}' >"$STUB_TS_DIR/status-1.json"
check "no such node: succeeds" 0 "$(run foo)"
check "no such node: one status call" 1 "$(calls)"

scenario gone
peer crabbox-foo false >"$STUB_TS_DIR/status-1.json"
peer crabbox-foo false >"$STUB_TS_DIR/status-2.json"
echo '{"Peer":{}}' >"$STUB_TS_DIR/status-3.json"
check "offline then gone: succeeds" 0 "$(run foo)"
check "offline then gone: says what it waits for" 1 "$(grep -c 'waiting for the stopped box crabbox-foo' "$work/out")"

scenario stuck
peer crabbox-foo false >"$STUB_TS_DIR/status-1.json"
check "offline for the whole limit: fails" 1 "$(run foo)"
check "offline for the whole limit: says to pick another slug" 1 "$(grep -c 'Pick a different slug' "$work/out")"

scenario online
peer crabbox-foo true >"$STUB_TS_DIR/status-1.json"
check "online: succeeds" 0 "$(run foo)"
check "online: no waiting message" 0 "$(grep -c waiting "$work/out" || true)"

scenario prefix
peer crabbox-foo-2 false >"$STUB_TS_DIR/status-1.json"
check "crabbox-foo-2 offline, asking for foo: no wait" 0 "$(run foo)"
check "crabbox-foo-2 offline, asking for foo: no waiting message" 0 "$(grep -c waiting "$work/out" || true)"

scenario public
peer crabbox-foo false >"$STUB_TS_DIR/status-1.json"
rc=0
CRABBOX_NETWORK=public PATH=$base_path wait_for_stale_name foo >"$work/out" 2>&1 || rc=$?
check "CRABBOX_NETWORK=public: succeeds" 0 "$rc"
check "CRABBOX_NETWORK=public: tailscale not called" 0 "$(calls)"

# No tailscale on PATH at all.
mkdir -p "$work/empty"
for t in python3 sleep; do ln -sf "$(command -v "$t")" "$work/empty/$t"; done
rc=0
PATH="$work/empty" wait_for_stale_name foo >"$work/out" 2>&1 || rc=$?
check "tailscale missing: succeeds" 0 "$rc"
check "tailscale missing: no waiting message" 0 "$(grep -c waiting "$work/out" || true)"


# cloud_route_leased (lib.sh): in a cloud session, the suffixed slug Crabbox leases under gets its route
# from the `provisioning` line, before the bootstrap wait dials it; the asked-for slug is not routed again.
cloud_route_box() { echo "routed $1" >>"$work/routes"; }
lease_output=$'leasing m9gd.2xlarge in subnet-1
provisioning provider=aws lease=cbx_1 slug=foo-a804 class=beast region=ap-southeast-1
provisioned lease=cbx_1 server=i-1 type=m9gd.2xlarge
leased cbx_1 slug=foo-a804 provider=aws server=i-1 type=m9gd.2xlarge'
: >"$work/routes"
out=$(printf '%s\n' "$lease_output" | cloud_route_leased foo)
check "cloud_route_leased passes the lease output through" "$lease_output" "$out"
check "cloud_route_leased routes the suffixed slug once" "routed foo-a804" "$(cat "$work/routes")"
: >"$work/routes"
printf '%s\n' "${lease_output//foo-a804/foo}" | cloud_route_leased foo >/dev/null
check "cloud_route_leased leaves the asked-for slug to up.sh" "" "$(cat "$work/routes")"

if [ "$fails" = 0 ]; then echo "all passed"; else echo "$fails failed"; exit 1; fi
