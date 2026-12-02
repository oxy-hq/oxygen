#!/usr/bin/env bash
# Runs on the shared Crabbox box. scripts/crabbox/rjust copies it to ~/.rjust/shared-box.sh on every call,
# so the box always runs the laptop's version.
#
#   shared-box.sh prepare <dir> [<repo> <rev>]...                     before the sync; exits 3 if a private git
#                                                                     dependency is missing from ~/.cargo
#   shared-box.sh run <dir> <rel> <slots> <min-free-gb> -- <cmd...>   after the sync; seeds a new dir, runs cmd
#   shared-box.sh status <slots>
#   shared-box.sh warm <slots> [<cmd...>]                            build the tree `rjust warm-seed` staged in
#                                                                     /work/rjust/seed-src in $BASE (default cmd:
#                                                                     just test-build), so new directories seed warm
#                                                                     (RJUST_WARM_SWEEP=1: then delete the units it did not read)
#   shared-box.sh seed-commit                                         the commit a warm last built or tried in $BASE
#
# Worktree directories live in /work/wt, beside Crabbox's build path and on the same filesystem, because
# seeding hardlinks from it: prepare-workdir.sh mounts the local NVMe at /work.
set -euo pipefail
BASE=/work/oxygen-internal
WT_ROOT=/work/wt
LEASE_DIR=$HOME/.cache/oxy/build-lease
# `rjust warm-seed` stages a tree of main here (under STAGE_LOCK), and `warm` builds it in $BASE (under
# WARM_LOCK). seed() takes WARM_LOCK shared, so a new directory is never seeded from a half-built $BASE.
# Only `warm` takes RUN_LOCK, so "a warm is running" is told apart from "a directory is being seeded".
# WARM_ATTEMPT holds the commit the last warm build started at, whether it is running, failed or done.
RJ_ROOT=/work/rjust
STAGE=$RJ_ROOT/seed-src
STAGE_LOCK=$RJ_ROOT/stage.lock
WARM_LOCK=$RJ_ROOT/warm.lock
RUN_LOCK=$RJ_ROOT/warm-run.lock
WARM_ATTEMPT=$RJ_ROOT/warm-attempt
WARM_MARK=$BASE/target/.rjust-warm.json
# What rjust's sync leaves alone in a worktree directory, plus what only $BASE holds.
WARM_EXCLUDES=(--exclude=/target/ --exclude=node_modules/ --exclude=/web-app/dist/ --exclude=/.oxy-dev/
  --exclude=/.crabbox/ --exclude=/.pnpm-store/ --exclude=/.rjust-commit)

die() { echo "rjust (box): $*" >&2; exit 1; }
# shellcheck disable=SC1091
[ ! -f "$HOME/.cargo/env" ] || . "$HOME/.cargo/env"

own_dir() { [ -d "$1" ] || { sudo mkdir -p "$1" && sudo chown "$(id -u):$(id -g)" "$1"; }; }

prepare() {
  local dir=$1 missing="" d
  shift
  # up.sh --no-app builds nothing, so without a restored cache (none in S3, another Rust version,
  # CRABBOX_CACHE=none) there is nothing to seed from: new directories then build cold.
  [ -d "$BASE/target/debug/build" ] ||
    echo "rjust (box): $BASE holds no restored build cache; the first build in $dir is cold" >&2
  [ "$(stat -c %d /work)" = "$(stat -c %d "$BASE")" ] ||
    die "$BASE is not on the same filesystem as /work (a box leased before prepare-workdir.sh mounted the disk at /work); stop it and lease a new one"
  own_dir "$WT_ROOT"
  own_dir "$RJ_ROOT"
  mkdir -p "$dir"
  while [ "$#" -ge 2 ]; do
    found=0
    for d in "$HOME"/.cargo/git/db/"$1"-*/; do
      [ -d "$d" ] && git --git-dir="$d" cat-file -e "$2^{commit}" 2>/dev/null && found=1 && break
    done
    [ "$found" = 1 ] || missing="$missing $1@${2:0:9}"
    shift 2
  done
  [ -z "$missing" ] || { echo "rjust (box): private git dependencies missing:$missing" >&2; exit 3; }
}

# A new directory gets the artifacts Crabbox restored and built in $BASE: hardlinked by seed-target.py,
# then the mtimes $BASE's artifacts were built against (seed-target.py normalizes mtimes with git, and
# the sync carries no .git). crates/server embeds web-app/dist, which rjust does not sync.
seed() {
  [ ! -d target/debug/build ] || return 0
  [ -d "$BASE/target/debug/build" ] || return 0   # nothing to seed from; prepare said so
  local start=$SECONDS
  # `warm` holds WARM_LOCK while it rewrites $BASE. Seed from a settled $BASE only: wait for it.
  own_dir "$RJ_ROOT"
  exec 9>"$WARM_LOCK"
  if ! flock -s -n 9; then
    echo "rjust (box): a warm-seed build is running in $BASE; waiting for it before seeding" >&2
    flock -s 9
    echo "rjust (box): warm-seed done after $((SECONDS - start))s" >&2
  fi
  [ -d "$BASE/web-app/dist" ] && [ ! -e web-app/dist ] && cp -a "$BASE/web-app/dist" web-app/dist
  if python3 "$BASE/scripts/seed-target.py" "$BASE" --dest "$PWD"; then
    [ ! -f "$BASE/target/.source-mtimes.json" ] || cp "$BASE/target/.source-mtimes.json" target/
    echo "rjust (box): seeded $PWD from $BASE in $((SECONDS - start))s"
  else
    echo "rjust (box): seeding failed; this directory builds cold" >&2
  fi
  [ ! -f "$WARM_MARK" ] || echo "rjust (box): seed built at $(sed -n 's/.*"commit":"\([0-9a-f]\{9\}\).*/\1/p' "$WARM_MARK")" >&2
  exec 9>&-
}

# The commit a warm build last started at (running, failed or done), else the commit $BASE was built at
# by `warm`, else the commit of the build cache it restored, else nothing. rjust's RJUST_WARM_SEED reads
# it, so a main that is being built, or that failed to build, is tried once, not after every recipe.
seed_commit() {
  local f
  [ ! -s "$WARM_ATTEMPT" ] || { cat "$WARM_ATTEMPT"; return 0; }
  for f in "$WARM_MARK" "$BASE/target/.crabbox-cache.json"; do
    [ ! -f "$f" ] || { sed -n 's/.*"commit":"\([0-9a-f]*\)".*/\1/p' "$f"; return 0; }
  done
}

# True when no build-lease slot is held. Waiting builds poll the slots, so they hold none.
lease_idle() {
  local i
  for ((i = 0; i < $1; i++)); do
    [ ! -e "$LEASE_DIR/slot-$i.lock" ] || flock -n "$LEASE_DIR/slot-$i.lock" true || return 1
  done
}

# Builds the newest tree rjust staged in $STAGE in $BASE, until $BASE is built at it: latest wins, so a
# tree staged while a build runs is built next, and an older one is never built over a newer one.
# One at a time (RUN_LOCK); a second call returns at once and leaves the newer tree to the first. A
# directory being seeded holds WARM_LOCK shared, and warm waits for it.
# Starts only when no build slot is held, so it never takes a slot from a waiting rjust, and runs under
# the lease and `nice` like any recipe. A failed build leaves the mark where it was.
warm() {
  local slots=$1 staged built
  shift
  [ "$#" -gt 0 ] || set -- just test-build
  own_dir "$RJ_ROOT"
  exec 7>"$RUN_LOCK"
  flock -n 7 || { echo "rjust (box): a warm-seed is already running; it builds the newest staged tree next"; return 0; }
  exec 8>"$WARM_LOCK"
  flock -n 8 || { echo "rjust (box): waiting for a directory to finish seeding from $BASE"; flock 8; }
  bash "$BASE/scripts/crabbox/wait-restore.sh"
  export CARGO_PROFILE_DEV_DEBUG=0 OXY_BUILD_SLOTS=$slots GIT_CEILING_DIRECTORIES=/work
  while :; do
    staged=$(cat "$STAGE/.rjust-commit" 2>/dev/null || true)
    [ -n "$staged" ] || die "nothing staged in $STAGE; run rjust warm-seed"
    built=$(sed -n 's/.*"commit":"\([0-9a-f]*\)".*/\1/p' "$WARM_MARK" 2>/dev/null || true)
    if [ "$staged" = "$built" ]; then echo "rjust (box): $BASE is built at ${staged:0:9}"; return 0; fi
    lease_idle "$slots" || { echo "rjust (box): a build slot is in use; not warming now (the next rjust warm-seed retries)"; return 0; }
    warm_once "$slots" "$staged" "$built" "$@"
  done
}

# One round of warm: copy the staged tree into $BASE and build it. <slots> <staged> <built> <cmd...>
warm_once() {
  local slots=$1 staged=$2 built=$3 from=${3:0:9} start=$SECONDS rc=0 stamp
  shift 3
  echo "rjust (box): warming $BASE: ${from:-the restored cache} -> ${staged:0:9}"
  echo "$staged" >"$WARM_ATTEMPT"
  flock "$STAGE_LOCK" rsync -a --checksum --delete "${WARM_EXCLUDES[@]}" "$STAGE/" "$BASE/"
  # No manifest when the box restored no cache: the record after the build starts one.
  if [ -f "$BASE/target/.source-mtimes.json" ]; then
    (cd "$BASE" && python3 scripts/crabbox/source-mtimes.py apply target/.source-mtimes.json | head -n 4)
  fi
  stamp=$(sweep_stamp)
  (cd "$BASE" && nice -n 10 "$@") || rc=$?
  if [ "$rc" != 0 ]; then
    echo "rjust (box): warm build at ${staged:0:9} failed (exit $rc) after $((SECONDS - start))s; the seed stays marked ${built:0:9}" >&2
    exit "$rc"
  fi
  (cd "$BASE" && python3 scripts/crabbox/source-mtimes.py record target/.source-mtimes.json)
  printf '{"commit":"%s","built_at":"%s","seconds":%s,"cmd":"%s"}\n' "$staged" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
    "$((SECONDS - start))" "$*" >"$WARM_MARK"
  echo "rjust (box): $BASE built at ${staged:0:9} in $((SECONDS - start))s"
  sweep_units "$stamp" "$slots"
}

# --- the sweep (RJUST_WARM_SWEEP=1): delete the build units the warm build did not read -----------------
# Cargo never deletes a superseded unit: an old test binary's hash, an old dependency version. cargo-sweep
# would, but 0.8.0 looks for target/debug/.fingerprint, which cargo 1.100's layout
# (target/debug/build/<pkg>/<hash>/{out,fingerprint}) does not have, so it cleans nothing. This applies
# its rule to that layout: a unit is live when the build read a file in its fingerprint/ after the stamp,
# by atime. /work is mounted noatime (prepare-workdir.sh), so sweep_stamp remounts it strictatime,lazytime
# and checks that a second read moves the atime (relatime moves it only once a day). Fails closed: no
# stamp, no sweep. incremental/ is left alone; the atime of a fresh unit's session does not move.

atime_tracks() {
  local f=$RJ_ROOT/atime-probe a1 a2
  echo probe >"$f"
  sleep 1.1; cat "$f" >/dev/null; a1=$(stat -c %X "$f")
  sleep 1.1; cat "$f" >/dev/null; a2=$(stat -c %X "$f")
  rm -f "$f"
  [ "$a2" -gt "$a1" ]
}

# Prints the stamp (epoch seconds) when the sweep is on and /work records reads, else nothing.
sweep_stamp() {
  [ "${RJUST_WARM_SWEEP:-0}" = 1 ] || return 0
  if ! atime_tracks && ! { sudo mount -o remount,strictatime,lazytime /work && atime_tracks; }; then
    echo "rjust (box): /work does not record reads; not sweeping this round" >&2
    return 0
  fi
  date +%s
}

# After a successful warm build, and only when no build slot is held. <stamp> <slots>
sweep_units() {
  local stamp=$1 before
  [ -n "$stamp" ] || return 0
  lease_idle "$2" || { echo "rjust (box): a build slot is in use; not sweeping this round"; return 0; }
  before=$(df -B1M --output=used /work | tail -1)
  python3 - "$BASE/target/debug/build" "$stamp" <<'SWEEP'
import os, shutil, sys
build, stamp = sys.argv[1], float(sys.argv[2])
swept = kept = 0
for pkg in os.listdir(build):
    pdir = os.path.join(build, pkg)
    for h in os.listdir(pdir) if os.path.isdir(pdir) else []:
        fp = os.path.join(pdir, h, "fingerprint")
        names = os.listdir(fp) if os.path.isdir(fp) else []
        if not names or max(os.stat(os.path.join(fp, x)).st_atime for x in names) >= stamp:
            kept += 1
            continue
        shutil.rmtree(os.path.join(pdir, h))
        swept += 1
print(f"rjust (box): swept {swept} build units the warm build did not read, kept {kept}")
SWEEP
  echo "rjust (box): the sweep freed $(((before - $(df -B1M --output=used /work | tail -1)) / 1024)) GiB on /work"
}

# Kill the command's whole process group when ssh's stdin closes (rjust was interrupted), so that an
# abandoned build does not keep its lease slot.
run_watched() {
  # A background job's stdin is /dev/null unless redirected, so hand the watcher ssh's stdin as fd 3.
  exec 3<&0
  setsid "$@" </dev/null &
  local pid=$! rc=0
  (cat <&3 >/dev/null; kill -TERM -- "-$pid" 2>/dev/null) &
  local watcher=$!
  wait "$pid" || rc=$?
  kill "$watcher" 2>/dev/null || true
  return "$rc"
}

run() {
  local dir=$1 rel=$2 slots=$3 min_free=$4 free
  shift 4
  [ "${1:-}" = -- ] && shift
  cd "$dir" || die "no $dir"
  cd "$(pwd -P)"
  # Keep git (seed-target.py asks it for the checkout root) from walking up out of the directory.
  export GIT_CEILING_DIRECTORIES=$WT_ROOT
  [ -f Cargo.toml ] || die "$dir holds no synced tree"
  seed
  # The sync carries the laptop's mtimes. Give every file whose content the manifest knows its recorded
  # mtime back, and stamp changed ones now; otherwise cargo can call a changed crate fresh. Crabbox's
  # cargo.sh does the same after its sync.
  if [ -f target/.source-mtimes.json ]; then
    python3 "$BASE/scripts/crabbox/source-mtimes.py" apply target/.source-mtimes.json --root "$PWD" | head -n 4
  fi
  free=$(df -BG --output=avail "$BASE" | tail -1 | tr -dc 0-9)
  [ "$free" -ge "$min_free" ] ||
    echo "rjust (box): WARNING only ${free}G free on $BASE (threshold ${min_free}G); see rjust status" >&2
  # CARGO_PROFILE_DEV_DEBUG=0: the cache was built with it (scripts/crabbox/cargo.sh), and it is part of
  # cargo's profile hash, so without it nothing restored is reused.
  export CARGO_PROFILE_DEV_DEBUG=0 OXY_BUILD_SLOTS=$slots
  cd "$rel"
  run_watched "$@"
}

status() {
  local slots=$1
  echo "== build lease (OXY_BUILD_SLOTS=$slots)"
  python3 - "$LEASE_DIR" <<'PY'
import fcntl, glob, json, os, re, sys, time
lease_dir, holders = sys.argv[1], set()
boot = time.time() - float(open("/proc/uptime").read().split()[0])
for path in sorted(glob.glob(os.path.join(lease_dir, "slot-*.lock"))):
    with open(path) as f:
        try:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
            fcntl.flock(f, fcntl.LOCK_UN)
            continue  # free
        except BlockingIOError:
            pass
        info = json.loads(f.read() or "{}")
    holders.add(info.get("pid"))
    print(f"  held  {os.path.basename(path)[:-5]}: {int(time.time() - info.get('since', time.time()))}s "
          f"in {info.get('cwd')}: {info.get('cmd')}")
waiting = []
for pid in os.listdir("/proc"):
    if not pid.isdigit() or int(pid) in holders:
        continue
    try:
        cmd = open(f"/proc/{pid}/cmdline", "rb").read().split(b"\0")
        if not any(c.endswith(b"build-lease.py") for c in cmd):
            continue
        ticks = int(open(f"/proc/{pid}/stat").read().rsplit(")", 1)[1].split()[19])
        since = boot + ticks / os.sysconf("SC_CLK_TCK")
        waiting.append((since, os.readlink(f"/proc/{pid}/cwd"), b" ".join(cmd[2:]).decode()[:120]))
    except OSError:
        continue
for since, cwd, cmd in sorted(waiting):
    print(f"  queue {int(time.time() - since)}s in {cwd}: {cmd}")
if not holders and not waiting:
    print("  idle")
PY
  echo "== worktree directories (bytes not shared with $BASE)"
  if compgen -G "$WT_ROOT/*" >/dev/null; then
    du -sh "$BASE" "$WT_ROOT"/* 2>/dev/null
  else
    echo "  none"
  fi
  echo "== seed ($BASE)"
  if [ -f "$WARM_MARK" ]; then cat "$WARM_MARK"; else echo "  as restored from the build cache: $(cat "$BASE/target/.crabbox-cache.json" 2>/dev/null || echo none)"; fi
  echo "== disk and memory"
  df -h "$BASE" | tail -1
  free -g | sed -n '1,2p'
  echo "load: $(cut -d' ' -f1-3 /proc/loadavg) on $(nproc) vCPUs"
}

cmd=${1:?usage: shared-box.sh prepare|run|status ...}
shift
case $cmd in
  prepare) prepare "$@" ;;
  run) run "$@" ;;
  status) status "$@" ;;
  warm) warm "$@" ;;
  seed-commit) seed_commit ;;
  *) die "unknown command $cmd" ;;
esac
