#!/usr/bin/env bash
# Runs on the laptop. Lease a box and bring the app up on it. Usage: up.sh [--size <name>] [--no-app] [--airhouse] <slug>
#
# --airhouse (or OXY_BOX_AIRHOUSE=1) also starts the local Airhouse and loads the demo data into it: 47 to 80 s
# more on a new box (README, "What a box shows"). The default is Postgres only; the SQL client and the demo-data
# pages are empty without it. It also gives the box the archive of the Airhouse images from the S3 build cache
# (prefetch-images.sh, "THE ARCHIVE"), loaded instead of pulled; the pull is the fallback.
#
# --size <name> picks the box size (CRABBOX_SIZE does too): small, standard (the default) or large. `up.sh --sizes`
# prints each size with its type, vCPUs, memory, price and when to use it. CRABBOX_SERVER_TYPES, when set,
# names exact instance types and wins over both (lib.sh, "Box sizes").
#
# --no-app leases, restores the cache, installs the toolchain and syncs the tree, but builds and starts
# nothing: the box is ready for builds and tests (scripts/crabbox/rjust leases this way).
#
# A new box restores the build cache from S3 (see refresh-cache.sh): a target/ built from main and the
# cargo registry and git databases. Only what differs on this tree is compiled. The restore runs in the
# background on the box, next to the toolchain install, while the tree syncs. Without a cache, or when the
# cache was built with another compiler, everything builds on the box, which takes about 15 minutes.
#
#   CRABBOX_CACHE=none     do not restore the cache (refresh-cache.sh does this)
#   CRABBOX_MAX_BOXES=<n>  how many boxes may run in the account before a new one is refused (default in lib.sh)
#   CRABBOX_MAX_BOXES_PER_PERSON=<n>  how many of them one person may run (default in lib.sh); 0: not checked
set -euo pipefail
usage='usage: up.sh [--size <name>] [--no-app] [--airhouse] <slug>   (up.sh --sizes lists the sizes)'
# A word up.sh does not take is refused before anything is leased, never skipped: the loop below took
# --help as the slug and went on towards a lease. Exit 2, as demo.sh does for an unknown option.
refuse() {
  { echo "up.sh: $1"; echo "$usage"; } >&2
  exit 2
}
# -h or --help anywhere, after the slug or in place of an option's value too, prints the help and wins over
# everything else on the line: the comment at the top of this file, without the "# ".
for arg in "$@"; do
  case $arg in
    -h | --help)
      sed -n '2,/^set /{/^#/s/^# \{0,1\}//p;}' "$0"
      exit 0
      ;;
  esac
done
no_app=0
while [ "$#" -gt 0 ]; do
  case $1 in
    --no-app) no_app=1; shift ;;
    --airhouse) export OXY_BOX_AIRHOUSE=1; shift ;;
    --size) CRABBOX_SIZE=${2:?--size needs a name: small, standard or large}; shift 2 ;;
    --size=*) CRABBOX_SIZE=${1#--size=}; shift ;;
    --sizes)
      cd "$(git rev-parse --show-toplevel)"
      # shellcheck source=scripts/crabbox/lib.sh
      . scripts/crabbox/lib.sh
      print_sizes
      exit 0
      ;;
    -*) refuse "unknown option $1" ;;
    *) break ;;
  esac
done
[ -n "${1:-}" ] || refuse "no slug given"
slug=$1
# Options go before the slug, and the slug is the last word: one after it (--no-app included; --help was
# taken above) would otherwise be ignored while the lease went on.
[ "$#" = 1 ] || refuse "nothing may follow the slug, got: ${*:2}"
[ -n "${AWS_PROFILE:-}" ] || { echo "AWS_PROFILE is not set. Run: export AWS_PROFILE=oxy-playground" >&2; exit 1; }
cd "$(git rev-parse --show-toplevel)"
# shellcheck source=scripts/crabbox/lib.sh
. scripts/crabbox/lib.sh
[ -n "${CRABBOX_SERVER_TYPES:-}" ] || require_size "${CRABBOX_SIZE:-$CRABBOX_DEFAULT_SIZE}"
keep_laptop_awake
require_private_network
cloud_route_box "$slug"

stop_cmd="AWS_PROFILE=$AWS_PROFILE scripts/crabbox/down.sh $slug"
log=$(mktemp "${TMPDIR:-/tmp}/crabbox-up.XXXXXX")
leased=0
on_exit() {
  local rc=$?
  rm -f "$log"
  [ "$rc" = 0 ] || [ "$leased" = 0 ] || echo "FAILED. The box may still be running. Stop it with: $stop_cmd" >&2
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

# Which cache to restore, decided before the box exists so that no time is lost once it does.
cache=""
urls=()
if [ "${CRABBOX_CACHE:-}" = none ]; then
  echo "CRABBOX_CACHE=none: not restoring the build cache"
else
  cache=$(cache_latest)
  if [ -z "$cache" ]; then
    echo "no build cache in s3://$CRABBOX_CACHE_BUCKET; building everything on the box (about 15 minutes). Make one with scripts/crabbox/refresh-cache.sh"
  elif [ "$(json_field "$cache" rust_key)" != "$(rust_key)" ]; then
    echo "NOTE: the build cache was made with Rust $(json_field "$cache" rust_key), this tree uses $(rust_key). Not restoring it; everything builds on the box (about 15 minutes). Rebuild the cache: scripts/crabbox/refresh-cache.sh"
    cache=""
  else
    prefix=$(json_field "$cache" prefix)
    echo "build cache: $prefix (commit $(json_field "$cache" commit | cut -c1-9))"
  fi
fi

# Whether this slug already has a box is read from AWS, never from whether SSH answers. A box that does
# not answer is still there: on 2026-12-02 an SSH probe failed during a lockout, and up.sh leased a second
# box, which Crabbox named luong-oltp-ui-6c5b and nothing used for an hour.
boxes=$(running_boxes)
if slug_has_box "$slug" <<<"$boxes"; then
  if ! crabbox run --id "$slug" --no-hydrate --no-sync --shell true >/dev/null 2>&1; then
    {
      echo "The box for $slug is running but does not answer on the private network. Not leasing another one."
      echo "A box leased before the boxes joined the private network (2026-12-02) is reached only at its public"
      echo "address: run up.sh again with CRABBOX_NETWORK=public, or stop it and start over: $stop_cmd"
    } >&2
    exit 1
  fi
  leased=1
  echo "lease $slug already exists, skipping warmup"
  note_size_not_applied "$slug" "$boxes"
else
  # A new box: refuse when the account already runs CRABBOX_MAX_BOXES of them (lib.sh).
  count=$(printf '%s' "$boxes" | grep -c . || true)
  if [ "$count" -ge "$CRABBOX_MAX_BOXES" ]; then
    {
      echo "Crabbox boxes running in this account: $count. The limit is $CRABBOX_MAX_BOXES. Not leasing another one."
      echo "Running now (slug, type, started):"
      echo "$boxes"
      echo "Stop one that is no longer needed: AWS_PROFILE=$AWS_PROFILE scripts/crabbox/down.sh <slug>"
      echo "To go over the limit on purpose, set CRABBOX_MAX_BOXES."
    } >&2
    exit 1
  fi
  # And when the person signed in on this laptop already runs CRABBOX_MAX_BOXES_PER_PERSON (lib.sh).
  require_room_for_person "$boxes"
  wait_for_stale_name "$slug"
  leased=1
  announce_size
  # The key and the control server go to this one command only. Crabbox puts the key in the box's user data,
  # and the box joins as crabbox-<slug> with tag:crabbox.
  ts_key=$(crabbox_tailnet_key) || { echo "could not read the private-network key $CRABBOX_TAILNET_KEY_PARAM from SSM" >&2; exit 1; }
  CRABBOX_TAILSCALE_AUTH_KEY=$ts_key TS_CONTROL_URL=$CRABBOX_CONTROL_URL step warmup lease_box "$slug" 2>&1 | cloud_route_leased "$slug" | tee "$log"
  unset ts_key
  # Crabbox leases under a suffixed slug (<slug>-a804) when the name is still held by an earlier lease,
  # for example a box that has stopped answering. Every later step must use the slug it leased.
  got=$(sed -n 's/^leased [^ ]* slug=\([^ ]*\) .*/\1/p' "$log" | tail -1)
  if [ -n "$got" ] && [ "$got" != "$slug" ]; then
    echo "NOTE: $slug is still held by an earlier lease, so Crabbox leased this box as $got. Using $got."
    slug=$got
    stop_cmd="AWS_PROFILE=$AWS_PROFILE scripts/crabbox/down.sh $slug"
  fi
  # Who leased it, for scripts/crabbox/usage.sh and the console (lib.sh, tag_box_owner). A failure here
  # costs only the tag: the box's RunInstances event still names its leaser.
  tag_box_owner "$slug" || echo "NOTE: could not tag the box with its owner; usage.sh still finds the owner in CloudTrail"
fi
# scripts/crabbox/rjust reads this line to learn the slug of the box it asked for.
echo "CRABBOX_SLUG $slug"
[ "${CRABBOX_NETWORK:-tailscale}" = public ] || note_if_relayed "$slug"

# Sign the URLs only now that the box exists. They are valid for 15 minutes, and a lease can take
# longer than that: on 2026-12-03 a warmup took 1,304 s (a box that never answered SSH, then no m9gd
# capacity in us-west-2a), and every URL signed before it answered 403 by the time the restore ran.
# With --airhouse, a fourth one for the archive of the Airhouse images, when it exists (lib.sh, prepare_urls).
while IFS= read -r url; do urls+=("$url"); done < <([ "$no_app" = 1 ] && OXY_BOX_AIRHOUSE=0; prepare_urls "${cache:+$prefix}")
# A failed presign inside the process substitution would otherwise just leave the list short.
[ -z "$cache" ] || [ "$(printf '%s\n' ${urls[@]+"${urls[@]}"} | grep -c '^https://')" -ge 3 ] || { echo "could not sign the three build cache URLs" >&2; exit 1; }

# Before the first sync: pin the build path, start the restore and start the toolchain install, so that
# both run while the tree syncs. The tree is not on the box yet, so setup-box.sh travels inside the
# script Crabbox uploads: prepare-workdir.sh with here-documents on top that write setup-box.sh and box-agent.py to /tmp.
prepare=$(mktemp "${TMPDIR:-/tmp}/crabbox-prepare.XXXXXX")
{
  echo '#!/usr/bin/env bash'
  echo "cat >/tmp/crabbox-setup-box.sh <<'CRABBOX_SETUP_BOX_EOF'"
  cat scripts/crabbox/setup-box.sh
  echo 'CRABBOX_SETUP_BOX_EOF'
  echo "cat >/tmp/crabbox-box-agent.py <<'CRABBOX_BOX_AGENT_EOF'"
  cat scripts/crabbox/box-agent.py
  echo 'CRABBOX_BOX_AGENT_EOF'
  cat scripts/crabbox/prepare-workdir.sh
} >"$prepare"
# The URLs must not reach the terminal. Crabbox prints the command line, URLs included, on stderr
# ("running on <ip> --script=..."), so stderr goes through the filter as well. For the same reason this
# run is never recorded: the local record keeps the command line as it was typed. --record-local=false
# and not just leaving the flag off, because a laptop can record every run by its user config
# (history.local.enabled), and only the explicit flag overrides that.
step prepare-workdir crabbox run --id "$slug" --no-hydrate --no-sync --record-local=false --script "$prepare" -- ${urls[@]+"${urls[@]}"} 2>&1 |
  grep -v 'X-Amz-Signature' | tee "$log"
rm -f "$prepare"
state=$(sed -n 's/^CRABBOX_BOX_STATE //p' "$log" | tail -1)
[ -n "$state" ] || { echo "prepare-workdir.sh did not report the box state" >&2; exit 1; }
# A box that already held artifacts reports what they were built from; a new box gets what is being restored.
[ "$state" != "{}" ] || state=${cache:-"{}"}

if [ "$state" != "{}" ] && [ "$(json_field "$state" cargo_lock_key)" != "$(cargo_lock_key)" ]; then
  echo "NOTE: Cargo.lock differs from the one the build cache was made from; the changed dependencies and everything that depends on them compile on the box. If that is slow, rebuild the cache: scripts/crabbox/refresh-cache.sh"
fi

# setup-box.sh waits for the copy started above, and is safe to run again: on a box that has the
# toolchain it takes about 4 s.
if [ "$no_app" = 1 ]; then
  # One run that syncs the tree, installs the toolchain and waits for the cache. No app.
  step setup-box crabbox run --id "$slug" --no-hydrate --record-local --shell 'scripts/crabbox/setup-box.sh && scripts/crabbox/wait-restore.sh'
  if [ "$(json_field "$state" private_git_key)" != "$(private_git_key)" ]; then
    step seed-cargo-git scripts/crabbox/seed-cargo-git.sh "$slug"
  fi
  echo "Total ${SECONDS}s. Nothing was built (--no-app)."
  echo "Stop it:  $stop_cmd"
  exit 0
elif [ "$(json_field "$state" private_git_key)" = "$(private_git_key)" ]; then
  # One run for setup, build and start: every `crabbox run` costs 15 to 20 s on top of its command. This one syncs the tree.
  step setup-build-run crabbox run --id "$slug" --no-hydrate --record-local --shell \
    "OXY_BOX_AIRHOUSE=${OXY_BOX_AIRHOUSE:-0} scripts/crabbox/setup-box.sh && OXY_BOX_AIRHOUSE=${OXY_BOX_AIRHOUSE:-0} scripts/crabbox/build-app.sh && OXY_BOX_AIRHOUSE=${OXY_BOX_AIRHOUSE:-0} scripts/crabbox/run-app.sh"
else
  # The box lacks a private git dependency this Cargo.lock names. Copy it from the laptop between setup and build.
  step setup-box crabbox run --id "$slug" --no-hydrate --record-local --shell 'scripts/crabbox/setup-box.sh && scripts/crabbox/wait-restore.sh'
  step seed-cargo-git scripts/crabbox/seed-cargo-git.sh "$slug"
  step build-and-run crabbox run --id "$slug" --no-hydrate --no-sync --record-local --shell "OXY_BOX_AIRHOUSE=${OXY_BOX_AIRHOUSE:-0} scripts/crabbox/build-app.sh && OXY_BOX_AIRHOUSE=${OXY_BOX_AIRHOUSE:-0} scripts/crabbox/run-app.sh"
fi

echo "Total ${SECONDS}s."
# The box's address on the private network, not its name: oxy.tech sends HSTS with includeSubDomains, so a
# browser that has been to oxy.tech forces http://crabbox-<slug>.tailnet.oxy.tech:3000 onto HTTPS, and the
# app answers plain HTTP (ERR_SSL_PROTOCOL_ERROR in Chrome, 2026-12-16). HSTS never covers an IP address.
box_ip=$(tailscale ip -4 "crabbox-$slug" 2>/dev/null | head -1 || true)
if [ -n "$box_ip" ]; then
  echo "Open it:  http://$box_ip:3000/dev-login?as=staff"
  echo "          or tunnel it: crabbox tunnel --id $slug --local-port 3000 3000, then http://127.0.0.1:3000/dev-login?as=staff"
else
  echo "Open it:  the box's 100.x address printed above (run-app.sh), at http://<ip>:3000/dev-login?as=staff"
  echo "          or tunnel it: crabbox tunnel --id $slug --local-port 3000 3000, then http://127.0.0.1:3000/dev-login?as=staff"
fi
# A Claude Code cloud session has no route to 100.x: its userspace Tailscale reaches the box only through
# the name cloud-session.sh's `route` maps to a loopback address and forwards with `tailscale nc`. So the
# session checks the app by that name (no browser there, so no HSTS) and hands the person the IP above.
if [ "${CLAUDE_CODE_REMOTE:-}" = true ]; then
  echo "Check it from this session: curl http://crabbox-$slug.$CRABBOX_TAILNET_DOMAIN:3000/api/ready"
  echo "          (100.x has no route from a cloud session; give the person the Open it link, not this name)"
fi
echo "After an edit: crabbox run --id $slug --no-hydrate --record-local --shell 'scripts/crabbox/rebuild-app.sh'"
echo "Read a run back: crabbox history --source local --limit 5, then crabbox logs <run id> --source local --tail 100"
echo "Stop it:  $stop_cmd"
