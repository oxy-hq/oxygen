#!/usr/bin/env bash
# Runs on the shared Crabbox box. scripts/crabbox/rjust copies it to ~/.rjust/shared-box.sh on every call,
# so the box always runs the laptop's version.
#
#   shared-box.sh prepare <dir> [<repo> <rev>]...                     before the sync; exits 3 if a private git
#                                                                     dependency is missing from ~/.cargo
#   shared-box.sh run <dir> <rel> <slots> <min-free-gb> -- <cmd...>   after the sync; seeds a new dir, runs cmd
#   shared-box.sh status <slots>
#
# Worktree directories live in /work/wt, beside Crabbox's build path and on the same filesystem, because
# seeding hardlinks from it: prepare-workdir.sh mounts the local NVMe at /work.
set -euo pipefail
BASE=/work/oxygen-internal
WT_ROOT=/work/wt
LEASE_DIR=$HOME/.cache/oxy/build-lease

die() { echo "rjust (box): $*" >&2; exit 1; }
# shellcheck disable=SC1091
[ ! -f "$HOME/.cargo/env" ] || . "$HOME/.cargo/env"

prepare() {
  local dir=$1 missing="" d
  shift
  # up.sh --no-app builds nothing, so without a restored cache (none in S3, another Rust version,
  # CRABBOX_CACHE=none) there is nothing to seed from: new directories then build cold.
  [ -d "$BASE/target/debug/build" ] ||
    echo "rjust (box): $BASE holds no restored build cache; the first build in $dir is cold" >&2
  [ "$(stat -c %d /work)" = "$(stat -c %d "$BASE")" ] ||
    die "$BASE is not on the same filesystem as /work (a box leased before prepare-workdir.sh mounted the disk at /work); stop it and lease a new one"
  [ -d "$WT_ROOT" ] || { sudo mkdir -p "$WT_ROOT" && sudo chown "$(id -u):$(id -g)" "$WT_ROOT"; }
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
  [ -d "$BASE/web-app/dist" ] && [ ! -e web-app/dist ] && cp -a "$BASE/web-app/dist" web-app/dist
  [ ! -d target/debug/build ] || return 0
  [ -d "$BASE/target/debug/build" ] || return 0   # nothing to seed from; prepare said so
  local start=$SECONDS
  if python3 "$BASE/scripts/seed-target.py" "$BASE" --dest "$PWD"; then
    [ ! -f "$BASE/target/.source-mtimes.json" ] || cp "$BASE/target/.source-mtimes.json" target/
    echo "rjust (box): seeded $PWD from $BASE in $((SECONDS - start))s"
  else
    echo "rjust (box): seeding failed; this directory builds cold" >&2
  fi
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
  *) die "unknown command $cmd" ;;
esac
