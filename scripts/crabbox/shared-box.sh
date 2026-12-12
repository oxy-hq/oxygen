#!/usr/bin/env bash
# Runs on the shared Crabbox box. scripts/crabbox/rjust copies it to ~/.rjust/shared-box-<sha>.sh, named by
# its content, so the box always runs the laptop's version and a running copy is never overwritten.
#
#   shared-box.sh prepare <dir> [<repo> <rev>]...                     before the sync; exits 3 if a private git
#                                                                     dependency is missing from ~/.cargo
#   shared-box.sh run <dir> <rel> <slots> <min-free-gb> -- <cmd...>   after the sync; seeds a new dir, runs cmd
#   shared-box.sh status <slots>
#   shared-box.sh warm <slots> [<cmd...>]                            build the tree `rjust warm-seed` staged in
#                                                                     /work/rjust/seed-src in $BASE (default cmd:
#                                                                     just test-build), so new directories seed warm
#                                                                     and delete what it did not use (RJUST_WARM_SWEEP, on
#                                                                     unless 0)
#   shared-box.sh seed-commit                                         the commit a warm last built or tried in $BASE
#   shared-box.sh forget <dir>                                        remove a worktree directory (rjust forget)
#   shared-box.sh slots <slots>                                       the build slots <slots> means here ("auto": by
#                                                                     the box's vCPUs and memory, below)
#   shared-box.sh ensure-swap                                         add the swap file (prepare runs it)
#   shared-box.sh gc <budget-gb> <max-days>                           remove idle directories of worktrees no longer
#                                                                     in use (RJUST_LIVE_DIRS names the live ones;
#                                                                     unset, every directory counts as live)
#
# Worktree directories live in /work/wt, beside Crabbox's build path and on the same filesystem, because
# seeding copies from it: prepare-workdir.sh mounts the local NVMe at /work.
#
# THE FIXED PATH. rustc's incremental cache is valid only at the absolute path it was built at (rustc's
# options.rs: `working_dir` is [TRACKED]; `--remap-path-prefix` is tracked too, so it cannot help). When
# /work is XFS (prepare-workdir.sh), a new directory's target/ is a reflink clone of $BASE's, incremental/
# included, and every recipe runs in a private mount namespace with its directory bind-mounted over
# $BASE. So every worktree builds at the same path as the seed and reuses the seed's incremental cache,
# and no artifact needs its paths rewritten, which is why a plain copy-on-write clone is a faithful one.
# On ext4 (a box leased before this, or one without a local disk) it falls back to seed-target.py's
# hardlinks and builds at the directory's own path.
set -euo pipefail
# The RJUST_BOX_* overrides (here, and the swap and slot ones below) exist for scripts/crabbox/shared-box.test.py;
# nothing else sets them.
BASE=${RJUST_BOX_BASE:-/work/oxygen-internal}
WT_ROOT=${RJUST_BOX_WT_ROOT:-/work/wt}
LEASE_DIR=$HOME/.cache/oxy/build-lease
# THE SEED'S LOCKS. Plain flock(1) on one box is all the coordination there is: every actor is a process
# on this machine, so no consensus protocol is needed.
#   - `rjust warm-seed` stages a tree of main in $STAGE under STAGE_LOCK (rsync on the box side).
#   - `warm` takes RUN_LOCK exclusive without waiting: two warms never run at once, and a second one
#     returns at once, leaving the newest staged tree to the first (it rebuilds until built == staged).
#   - Each warm build queues for a build slot like any recipe (build-lease.py, at nice 10), and only once
#     it holds one takes WARM_LOCK exclusive, waiting for any directory being seeded to finish. It rewrites
#     $BASE only while it holds both, and lets both go after each build.
#   - seed() and prefill clone the last settled seed ($SETTLED, under SETTLED_LOCK shared), which a warm
#     never writes into: it builds in $BASE and then swaps a fresh copy in. So a new directory never sees
#     a half-built seed and never waits for a warm build. Seeders never wait for each other. Without a
#     settled copy (an ext4 box, or before the first warm) they read $BASE under WARM_LOCK shared and
#     wait for a warm build in progress, as before.
#   - A recipe in a directory that is already seeded never takes WARM_LOCK, so it waits on a warm only as
#     it would on any recipe: for a build slot.
# WARM_ATTEMPT holds the commit the last warm build started at, whether it is running, failed or done.
RJ_ROOT=${RJUST_BOX_RJ_ROOT:-/work/rjust}
STAGE=$RJ_ROOT/seed-src
STAGE_LOCK=$RJ_ROOT/stage.lock
WARM_LOCK=$RJ_ROOT/warm.lock
RUN_LOCK=$RJ_ROOT/warm-run.lock
WARM_ATTEMPT=$RJ_ROOT/warm-attempt
# The last settled seed: a reflink copy of all of $BASE that warm publishes before its first build and
# after each successful one. New directories clone it, so they never wait for a warm build. SETTLED_LOCK
# is taken exclusive only for the rename that swaps a new copy in, an instant.
SETTLED=$RJ_ROOT/settled
SETTLED_LOCK=$RJ_ROOT/settled.lock
WARM_MARK=$BASE/target/.rjust-warm.json
# What rjust's sync leaves alone in a worktree directory, plus what only $BASE holds.
# A directory's own files: when its recipe last ran (gc evicts the oldest), the lock its recipe holds
# shared (gc and forget never take a directory a recipe holds), and how its target/ was seeded.
# All in target/, which rjust's sync leaves alone (--delete would remove them anywhere else).
LAST_RUN=target/.rjust-last-run
BUSY=target/.rjust-busy
SEEDED=target/.rjust-seeded
WARM_EXCLUDES=(--exclude=/target/ --exclude=node_modules/ --exclude=/web-app/dist/ --exclude=/.oxy-dev/
  --exclude=/.crabbox/ --exclude=/.pnpm-store/ --exclude=/.rjust-commit)

die() { echo "rjust (box): $*" >&2; exit 1; }
# shellcheck disable=SC1091
[ ! -f "$HOME/.cargo/env" ] || . "$HOME/.cargo/env"

# BUILD SLOTS. rjust sends "auto" (RJUST_BUILD_SLOTS) and the box sizes its own: (vCPUs + 4) / 6 slots
# (8 -> 2, 16 -> 3, 32 -> 6), and at most one per 10 GiB of memory. Memory, because a slot's peak is its
# link: on 2026-12-03 an m9gd.2xlarge (8 vCPU, 32 GiB) with 2 builds linking peaked at 18.6 GB used (p99
# 16 GB), so 3 slots on a c9gd.4xlarge (16 vCPU, 32 GiB) come to about 28 GB at peak. CPU decides the
# count; memory only caps it, and the swap file below catches a peak over it. build-lease.py's own
# default (one per 6 cores and 8 GiB, rounded down) gives 1 on 8 vCPUs, which is why rjust passes a value.
# A number is used as it is.
slot_count() {
  local want=$1 cpus mem_gib by_cpu by_mem
  case $want in
    auto) ;;
    '' | *[!0-9]* | 0) die "build slots: $want is neither auto nor a positive number" ;;
    *) echo "$want"; return ;;
  esac
  cpus=$(nproc)
  mem_gib=$(($(sed -n 's/^MemTotal: *\([0-9]*\) kB/\1/p' "${RJUST_BOX_MEMINFO:-/proc/meminfo}") / 1048576))
  by_cpu=$(((cpus + 4) / 6))
  by_mem=$((mem_gib / 10))
  [ "$by_cpu" -ge 1 ] || by_cpu=1
  [ "$by_mem" -ge 1 ] || by_mem=1
  echo $((by_cpu < by_mem ? by_cpu : by_mem))
}

# JOBS PER SLOT. Nothing capped cargo's parallelism, so each slot's cargo ran nproc jobs: 3 slots x 16 = 48
# rustc on 16 cores, up to 247 rustc/cc/ld processes, 600+ load, the 16 GB swap file full within 2 minutes.
# Measured 2026-12-04 on the c9gd.4xlarge, 3 recipes at once (`rjust test-build`, a workspace-wide rebuild),
# defaults against CARGO_BUILD_JOBS=6, quiet box:
#   16 jobs each   1052 s and 1161 s   30.3 GB used, swap full (16 GB), 3 and 4 OOM kills (systemd, ld);
#                                       the first run lost all 3 recipes (ssh exit 255), the second 2 of 3 (ld killed)
#   6 jobs each    124 s and 119 s     19.7 GB and 18.8 GB used, 12 GB available at the low, no kills, all 3 passed
#   1 recipe alone 48 s at 16 jobs, 53 s at 6 (+10%): the price of the cap for a lone build.
# So total jobs ~ cores: ceil(vCPUs / slots), 6 on this box, never under 2. A number of slots from
# RJUST_BUILD_SLOTS moves it too, since it is derived from slot_count.
jobs_per_slot() {
  local slots=$1 cpus jobs
  cpus=$(nproc)
  jobs=$(((cpus + slots - 1) / slots))
  [ "$jobs" -ge 2 ] || jobs=2
  echo "$jobs"
}

# SWAP, the OOM guard. 3 slots on 32 GiB leave about 4 GB of headroom at a link peak, and when that runs
# out the kernel kills a link (a recipe fails with signal 9, which reads like a compiler crash). A swap
# file on the local NVMe that /work is on (the gd instances' disk, 474 to 950 GB) lets that peak spill a
# few GB instead. swappiness 10: anonymous pages move out only under real pressure, so a build that fits
# never touches it. It is the safety net, not room for more slots: the box is CPU-bound.
# Idempotent and under a lock (several rjust prepare at once): an active swap file is left alone; one
# left from an earlier run is reused (mkswap again, which is instant); a reboot keeps the file and the
# fstab line (nofail) turns it back on once /work is mounted, and the next prepare does it otherwise.
# The file lives at /work/swapfile, beside $BASE and $WT_ROOT, where no seed, sync or gc looks; gc's disk
# budget leaves it out (work_used_gb).
SWAP_FILE=${RJUST_BOX_SWAP_FILE:-/work/swapfile}
SWAP_GB=${RJUST_SWAP_GB:-16}
FSTAB=${RJUST_BOX_FSTAB:-/etc/fstab}
SWAP_SYSCTL=${RJUST_BOX_SWAP_SYSCTL:-/etc/sysctl.d/90-rjust-swap.conf}
# swap_from <how>: make $SWAP_FILE with <how> (fallocate or dd) and turn it on. Any step failing returns
# non-zero with its error on stderr; the file is then removed, so a half-written one never holds the disk.
swap_from() {
  local made
  if [ "$1" = fallocate ]; then made="sudo fallocate -l ${SWAP_GB}G $SWAP_FILE"; else made="sudo dd if=/dev/zero of=$SWAP_FILE bs=1M count=$((SWAP_GB * 1024)) status=none"; fi
  if $made && sudo chmod 600 "$SWAP_FILE" && sudo mkswap -q "$SWAP_FILE" >/dev/null && sudo swapon "$SWAP_FILE"; then
    return 0
  fi
  sudo rm -f "$SWAP_FILE"
  return 1
}

# The swap file's fstab line (nofail: a boot before /work is mounted goes on without it) and swappiness.
persist_swap() {
  { grep -qs "^$SWAP_FILE " "$FSTAB" || echo "$SWAP_FILE none swap sw,nofail 0 0" | sudo tee -a "$FSTAB" >/dev/null; } &&
    echo "vm.swappiness=10" | sudo tee "$SWAP_SYSCTL" >/dev/null && sudo sysctl -q vm.swappiness=10
}

# Never fails: swap is a safety net, so a box that cannot have it builds without it (prepare calls it with
# `|| true` as well).
ensure_swap() {
  local root
  root=$(dirname "$SWAP_FILE")
  [ -d "$root" ] || return 0
  # Only on the local disk: on the root volume (gp3, 125 MB/s) swap would stall a link worse than an OOM.
  [ "$(findmnt -n -o SOURCE --target "$root" 2>/dev/null)" != "$(findmnt -n -o SOURCE /)" ] || return 0
  ( flock 9
    swapon --show=NAME --noheadings 2>/dev/null | grep -qx "$SWAP_FILE" && exit 0
    # Tried and failed on this box: say so once per recipe, but do not write 16 GB again each time.
    [ ! -e "$RJ_ROOT/swap-failed" ] || { echo "rjust (box): WARNING no swap on this box (see $RJ_ROOT/swap-failed)" >&2; exit 0; }
    # A file of the right size from an earlier run (a reboot) only needs mkswap and swapon again.
    if [ "$(stat -c %s "$SWAP_FILE" 2>/dev/null || echo 0)" = $((SWAP_GB * 1073741824)) ] &&
      sudo mkswap -q "$SWAP_FILE" >/dev/null 2>&1 && sudo swapon "$SWAP_FILE" 2>/dev/null; then
      :
    else
      sudo rm -f "$SWAP_FILE"
      # fallocate is instant; XFS swaps from its unwritten extents. dd when the filesystem refuses either.
      swap_from fallocate 2>/dev/null || swap_from dd 2>"$RJ_ROOT/swap-failed" || {
        echo "rjust (box): WARNING could not turn on swap at $SWAP_FILE ($(tr '\n' ' ' <"$RJ_ROOT/swap-failed")); builds run without it" >&2
        exit 0
      }
      rm -f "$RJ_ROOT/swap-failed"
    fi
    persist_swap || echo "rjust (box): WARNING swap is on, but its fstab line or vm.swappiness=10 was not written" >&2
    echo "rjust (box): swap on: ${SWAP_GB}G at $SWAP_FILE, vm.swappiness=$(cat /proc/sys/vm/swappiness 2>/dev/null)" >&2
  ) 9>"$RJ_ROOT/swap.lock" || echo "rjust (box): WARNING swap setup failed; builds run without it" >&2
  return 0
}

own_dir() { [ -d "$1" ] || { sudo mkdir -p "$1" && sudo chown "$(id -u):$(id -g)" "$1"; }; }

# prefill <dir>: a new worktree directory starts as a copy of the seed's tree, so rjust's first sync sends
# only what the worktree changed. The laptop reaches the box through a Tailscale relay when no direct
# path forms (2026-12-03: "via DERP(sea)", 192 ms), where a whole tree (about 280 MiB) took 133 to 620 s
# against 6 s for a sync with little changed. The sync's --checksum compares content, so the seed's
# mtimes never stand in for the worktree's, and --delete removes what the worktree does not have.
prefill() {
  local dir=$1 start=$SECONDS
  [ ! -e "$dir" ] || return 0
  mkdir -p "$dir"
  [ -f "$BASE/Cargo.toml" ] || return 0
  if [ -f "$SETTLED/Cargo.toml" ] && (flock -s 9 && rsync -a "${WARM_EXCLUDES[@]}" "$SETTLED/" "$dir/") 9>"$SETTLED_LOCK"; then
    echo "rjust (box): started $dir from the settled seed's tree in $((SECONDS - start))s, so the first sync sends only the differences" >&2
    return 0
  fi
  # A warm build rewrites $BASE under WARM_LOCK. Take it shared without waiting: while a warm runs, skip
  # the copy rather than block for the whole build. Any failure only costs the full first sync.
  if ! (flock -s -n 9 && rsync -a "${WARM_EXCLUDES[@]}" "$BASE/" "$dir/") 9>"$WARM_LOCK"; then
    echo "rjust (box): could not start $dir from the seed's tree (a warm-seed is running, or the copy failed); the first sync sends the whole tree" >&2
    return 0
  fi
  echo "rjust (box): started $dir from the seed's tree in $((SECONDS - start))s, so the first sync sends only the differences" >&2
}

prepare() {
  local dir=$1 missing="" d
  shift
  # up.sh --no-app builds nothing, so without a restored cache (none in S3, another Rust version,
  # CRABBOX_CACHE=none) there is nothing to seed from: new directories then build cold.
  [ -d "$BASE/target/debug/build" ] ||
    echo "rjust (box): $BASE holds no restored build cache; the first build in $dir is cold" >&2
  [ "$(stat -c %d /work)" = "$(stat -c %d "$BASE")" ] ||
    die "$BASE is not on the same filesystem as /work (a box leased before prepare-workdir.sh mounted the disk at /work); stop it and lease a new one"
  # A failed restore leaves a partial target/ that looks like a seed. Refuse the box (wait-restore.sh
  # also waits for a restore still running, and passes when none was started).
  bash "$BASE/scripts/crabbox/wait-restore.sh" >&2 ||
    die "this box's build cache restore failed (above); stop it with rjust down and run rjust again"
  own_dir "$WT_ROOT"
  own_dir "$RJ_ROOT"
  ensure_swap || true
  prefill "$dir"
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

# seed_from_settled <start>: clone the last settled seed, without waiting for any warm build.
seed_from_settled() {
  local start=$1 rc=0
  exec 9>"$SETTLED_LOCK"
  flock -s 9
  if [ -d "$SETTLED/web-app/dist" ] && [ ! -e web-app/dist ]; then cp -a --reflink=auto "$SETTLED/web-app/dist" web-app/dist || rc=1; fi
  cp -a --reflink=always "$SETTLED/target/." target/ || rc=1
  exec 9>&-
  [ "$rc" = 0 ] || return 1
  echo clone >"$SEEDED"
  echo "rjust (box): cloned the settled seed into $PWD in $((SECONDS - start))s (copy-on-write; builds at $BASE; a warm build does not hold it up)"
  [ ! -f target/.rjust-warm.json ] || echo "rjust (box): seed built at $(sed -n 's/.*"commit":"\([0-9a-f]\{9\}\).*/\1/p' target/.rjust-warm.json)" >&2
}

# publish_settled: make $SETTLED a copy of $BASE as it is now. Called by warm while it holds WARM_LOCK
# exclusive, so $BASE is settled. The copy is made beside it and swapped in under SETTLED_LOCK.
publish_settled() {
  local new=$SETTLED.new old=$SETTLED.old start=$SECONDS
  reflink_ok || return 0
  rm -rf "$new" "$old"
  cp -a --reflink=always "$BASE" "$new" || { rm -rf "$new"; echo "rjust (box): could not copy $BASE to $new; new directories keep the previous settled seed" >&2; return 0; }
  (
    flock -x 9
    [ ! -e "$SETTLED" ] || mv "$SETTLED" "$old"
    mv "$new" "$SETTLED"
  ) 9>"$SETTLED_LOCK"
  rm -rf "$old"
  echo "rjust (box): published the settled seed in $((SECONDS - start))s"
}

# True when /work can clone a file without copying it (XFS with reflink, prepare-workdir.sh).
reflink_ok() {
  local probe=$RJ_ROOT/reflink-probe rc=0
  [ "$(stat -f -c %T "$BASE")" = xfs ] || return 1
  own_dir "$RJ_ROOT"
  echo probe >"$probe"
  cp --reflink=always "$probe" "$probe.clone" 2>/dev/null || rc=1
  rm -f "$probe" "$probe.clone"
  return "$rc"
}

# in_fixed_path <dir> <rel> <cmd...>: run cmd in <dir>/<rel> with <dir> bind-mounted over $BASE, in a
# private mount namespace, as this user. Only this process tree sees the mount: $BASE stays the seed for
# everyone else, and two directories can build at $BASE at once, each in its own namespace.
in_fixed_path() {
  local dir=$1 rel=$2 envf
  shift 2
  # sudo resets the environment (and refuses --preserve-env here), and the recipe needs all of it:
  # CARGO_PROFILE_DEV_DEBUG=0 above all, which is in cargo's profile hash, so without it every unit is
  # built again under another hash. So this user's exported variables go through a file the inner
  # step sources (fixed_path_inner) and then deletes.
  envf=$(mktemp /tmp/rjust-env.XXXXXX)
  # The inner step deletes it; this covers a failure before it runs (sudo, unshare, the mount) and a
  # kill. This process runs only this function (the fixed-path subcommand), so EXIT is the right time.
  # shellcheck disable=SC2064  # expand now: envf is local
  trap "rm -f '$envf'" EXIT
  trap 'exit 143' TERM HUP INT   # so a kill exits through the EXIT trap
  export -p | grep -v '^declare -[a-zA-Z]*r' >"$envf"
  sudo unshare --mount --propagation private -- bash -c '
    mount --bind "$1" "$2" || exit 125
    self=$3 dest=$2/$4 user=$5 group=$6 envf=$7
    shift 7
    exec setpriv --reuid="$user" --regid="$group" --init-groups bash "$self" fixed-path-inner "$envf" "$dest" "$@"' \
    _ "$dir" "$BASE" "${BASH_SOURCE[0]}" "$rel" "$(id -u)" "$(id -g)" "$envf" "$@"
}

# fixed_path_inner <env-file> <dir> <cmd...>: as this user, inside the namespace.
fixed_path_inner() {
  local envf=$1 dest=$2
  shift 2
  # shellcheck disable=SC1090  # written by in_fixed_path
  . "$envf"
  rm -f "$envf"
  cd "$dest" || exit 125
  exec "$@"
}

# A new directory gets the artifacts Crabbox restored and built in $BASE: reflink-cloned or hardlinked
# by seed-target.py (see "THE FIXED PATH" above),
# then the mtimes $BASE's artifacts were built against (seed-target.py normalizes mtimes with git, and
# the sync carries no .git). crates/server embeds web-app/dist, which rjust does not sync.
seed() {
  [ ! -d target/debug/build ] || return 0
  [ -d "$BASE/target/debug/build" ] || return 0   # nothing to seed from; prepare said so
  local start=$SECONDS
  own_dir "$RJ_ROOT"
  if [ -d "$SETTLED/target/debug/build" ] && reflink_ok && seed_from_settled "$start"; then
    return 0
  fi
  # `warm` holds WARM_LOCK while it rewrites $BASE. Seed from a settled $BASE only: wait for it.
  exec 9>"$WARM_LOCK"
  if ! flock -s -n 9; then
    echo "rjust (box): a warm-seed build is running in $BASE; waiting for it before seeding" >&2
    flock -s 9
    echo "rjust (box): warm-seed done after $((SECONDS - start))s" >&2
  fi
  [ -d "$BASE/web-app/dist" ] && [ ! -e web-app/dist ] && cp -a "$BASE/web-app/dist" web-app/dist
  # Into the existing target/ (it holds only run's lock and stamp so far), never target/target.
  if reflink_ok && cp -a --reflink=always "$BASE/target/." target/; then
    # The whole target/, incremental/ included, shared block for block until either side writes.
    echo clone >"$SEEDED"
    echo "rjust (box): cloned $BASE/target into $PWD in $((SECONDS - start))s (copy-on-write; builds at $BASE)"
  elif python3 "$BASE/scripts/seed-target.py" "$BASE" --dest "$PWD"; then
    [ ! -f "$BASE/target/.source-mtimes.json" ] || cp "$BASE/target/.source-mtimes.json" target/
    echo hardlink >"$SEEDED"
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

# Builds the newest tree rjust staged in $STAGE in $BASE, until $BASE is built at it: latest wins, so a
# tree staged while a build runs is built next, and an older one is never built over a newer one. The
# locks are THE SEED'S LOCKS above. A failed build leaves the mark where it was.
warm() {
  local slots jobs staged built
  slots=$(slot_count "$1")
  jobs=$(jobs_per_slot "$slots")
  shift
  [ "$#" -gt 0 ] || set -- just test-build
  own_dir "$RJ_ROOT"
  exec 7>"$RUN_LOCK"
  flock -n 7 || { echo "rjust (box): a warm-seed is already running; it builds the newest staged tree next"; return 0; }
  bash "$BASE/scripts/crabbox/wait-restore.sh"
  export CARGO_PROFILE_DEV_DEBUG=0 OXY_BUILD_SLOTS=$slots CARGO_BUILD_JOBS=$jobs GIT_CEILING_DIRECTORIES=/work
  # One build per round, each under its own build slot and WARM_LOCK, both let go between rounds: a
  # directory that needs seeding, or a recipe that needs a slot, waits for at most one warm build, never
  # for a run of them. The slot comes first and WARM_LOCK second, so while a round only queues for a
  # slot, new directories still seed. RUN_LOCK (fd 7) is held across the rounds.
  while :; do
    staged=$(cat "$STAGE/.rjust-commit" 2>/dev/null || true)
    [ -n "$staged" ] || die "nothing staged in $STAGE; run rjust warm-seed"
    built=$(sed -n 's/.*"commit":"\([0-9a-f]*\)".*/\1/p' "$WARM_MARK" 2>/dev/null || true)
    if [ "$staged" = "$built" ]; then echo "rjust (box): $BASE is built at ${staged:0:9}"; return 0; fi
    nice -n 10 python3 "$BASE/scripts/build-lease.py" bash "${BASH_SOURCE[0]}" warm-held "$slots" "$@"
  done
}

# warm-held <slots> <cmd...>: one round of warm, run by build-lease.py while it holds a build slot.
warm_held() {
  local slots=$1 staged built
  shift
  exec 8>"$WARM_LOCK"
  flock -n 8 || { echo "rjust (box): waiting for a directory to finish seeding from $BASE"; flock 8; }
  # Before the first build rewrites $BASE, keep what is there as the settled seed.
  [ -d "$SETTLED" ] || publish_settled
  staged=$(cat "$STAGE/.rjust-commit" 2>/dev/null || true)
  built=$(sed -n 's/.*"commit":"\([0-9a-f]*\)".*/\1/p' "$WARM_MARK" 2>/dev/null || true)
  [ "$staged" = "$built" ] || warm_once "$slots" "$staged" "$built" "$@"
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
  # The stand-in shell goes into the seed and is built with it, so clones get an oxy-server that already
  # embeds it instead of each rebuilding oxy-server and its test binaries once (6.84 GiB, 2026-12-03).
  (cd "$BASE" && shell_stub)
  (cd "$BASE" && "$@") || rc=$?   # already at nice 10 and holding a build slot (warm)
  if [ "$rc" != 0 ]; then
    echo "rjust (box): warm build at ${staged:0:9} failed (exit $rc) after $((SECONDS - start))s; the seed stays marked ${built:0:9}" >&2
    exit "$rc"
  fi
  (cd "$BASE" && python3 scripts/crabbox/source-mtimes.py record target/.source-mtimes.json)
  printf '{"commit":"%s","built_at":"%s","seconds":%s,"cmd":"%s"}\n' "$staged" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
    "$((SECONDS - start))" "$*" >"$WARM_MARK"
  echo "rjust (box): $BASE built at ${staged:0:9} in $((SECONDS - start))s"
  sweep_units "$stamp" "$slots"
  publish_settled
}

# --- the sweep: delete what the warm build did not use (RJUST_WARM_SWEEP, on unless 0) ------------------
# Cargo never deletes a superseded unit: an old test binary's hash, an old dependency version. Each warm at
# a new main left the last one's behind, and new worktrees clone the whole seed: on 2026-12-03 it grew from
# 75 to 103 GiB in a day (69 GiB build/, 34 GiB incremental/; build/oxy-server alone held 53 hashes, 21 GiB).
# The settled copy needs only the latest build's outputs. cargo-sweep would do this, but 0.8.0 looks for
# target/debug/.fingerprint, which cargo 1.100's layout (target/debug/build/<pkg>/<hash>/{out,fingerprint};
# no deps/ or .fingerprint/ at all) does not have, so it cleans nothing.
# How a build records use, per directory:
#   - build/<pkg>/<hash>: cargo READS a fresh unit's fingerprint/ files to decide it is fresh and writes
#     nothing, so a unit the build needed but did not rebuild keeps its old mtime. mtime would delete
#     every fresh unit; the read is the only mark. So a unit is live when a file in its fingerprint/ was
#     read after the stamp, by atime. /work is mounted noatime (prepare-workdir.sh), so sweep_stamp
#     remounts it strictatime,lazytime and checks that a second read moves the atime (relatime moves it
#     only once a day). Fails closed: no stamp, no sweep.
#   - incremental/<crate>-<hash>: rustc alone touches it, and only when it compiles that crate (a new
#     session directory moves the directory's mtime); for a fresh unit nothing reads it, and its name
#     (rustc's StableCrateId) cannot be tied to a unit's hash. Each warm at a new main makes new ones
#     (build/oxy-server had 53 hashes, incremental/ 15 oxy_server-* of about 200 MB each). Names are not
#     unique per target: the `oxy` lib (crates/composition/config-loader) and the `oxy` bin (crates/server) share one, every
#     build script is `build_script_build`, every integration test binary `integration`. So per name, as
#     pack-cache.sh prunes: count the workspace targets with that name (cargo metadata --no-deps; a lib or
#     bin twice, for its test build), and always keep that many newest directories. Beyond those, one goes
#     when it was written before the stamp and more than RJUST_SWEEP_INCR_WINDOW seconds (default 1800,
#     longer than a warm build) before the name's newest: an earlier main's. A name no workspace target
#     has is left alone, and without cargo metadata no incremental directory is swept. Deleting one never
#     makes cargo rebuild anything (fingerprints do not name it); at worst the next edit of that crate
#     compiles it from scratch, once.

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
  [ "${RJUST_WARM_SWEEP:-1}" != 0 ] || return 0
  if ! atime_tracks && ! { sudo mount -o remount,strictatime,lazytime /work && atime_tracks; }; then
    echo "rjust (box): /work does not record reads; not sweeping this round" >&2
    return 0
  fi
  date +%s
}

# After a successful warm build, inside WARM_LOCK, so no directory is being cloned from $BASE meanwhile.
# Directories already seeded own their files (clone or hardlink), so deleting $BASE's never touches them.
# <stamp> <slots>
sweep_units() {
  local stamp=$1 before
  [ -n "$stamp" ] || return 0
  before=$(df -B1M --output=used "$BASE" | tail -1)
  local meta=$RJ_ROOT/sweep-metadata.json
  (cd "$BASE" && cargo metadata --no-deps --format-version 1 --offline) >"$meta" 2>/dev/null || rm -f "$meta"
  python3 - "$BASE/target/debug" "$stamp" "$meta" <<'SWEEP'
import collections, json, os, shutil, sys
debug, stamp, meta = sys.argv[1], float(sys.argv[2]), sys.argv[3]
build, incr = os.path.join(debug, "build"), os.path.join(debug, "incremental")

def size(path):
    total = 0
    for root, _, files in os.walk(path):
        for f in files:
            try:
                total += os.lstat(os.path.join(root, f)).st_blocks * 512
            except OSError:
                pass
    return total

swept = kept = freed = 0
for pkg in sorted(os.listdir(build)) if os.path.isdir(build) else []:
    pdir = os.path.join(build, pkg)
    for h in os.listdir(pdir) if os.path.isdir(pdir) else []:
        fp = os.path.join(pdir, h, "fingerprint")
        names = os.listdir(fp) if os.path.isdir(fp) else []
        if not names or max(os.stat(os.path.join(fp, x)).st_atime for x in names) >= stamp:
            kept += 1
            continue
        freed += size(os.path.join(pdir, h))
        shutil.rmtree(os.path.join(pdir, h))
        swept += 1
print(f"rjust (box): swept {swept} build units the warm build did not read ({freed / 2**30:.1f} GiB), kept {kept}")

def touched(d):
    """When rustc last wrote into an incremental directory: its own mtime or a session's inside it."""
    t = os.stat(d).st_mtime
    for s in os.listdir(d):
        try:
            t = max(t, os.stat(os.path.join(d, s)).st_mtime)
        except OSError:
            pass
    return t

window = float(os.environ.get("RJUST_SWEEP_INCR_WINDOW", "1800"))
targets = collections.Counter()
try:
    for p in json.load(open(meta))["packages"]:
        for t in p["targets"]:
            if "custom-build" in t["kind"]:
                targets["build_script_build"] += 1
                continue
            twice = t.get("test", True) and any(k in ("lib", "rlib", "proc-macro", "bin") for k in t["kind"])
            targets[t["name"].replace("-", "_")] += 2 if twice else 1
except (OSError, ValueError, KeyError):
    print("rjust (box): no cargo metadata for the workspace; not sweeping incremental/")
    incr = None
by_crate = {}
for name in os.listdir(incr) if incr and os.path.isdir(incr) else []:
    d = os.path.join(incr, name)
    if os.path.isdir(d) and "-" in name:
        by_crate.setdefault(name.rsplit("-", 1)[0], []).append((touched(d), d))
swept = kept = freed = 0
for crate, dirs in by_crate.items():
    dirs.sort(reverse=True)
    newest, keep = dirs[0][0], targets[crate]
    for i, (t, d) in enumerate(dirs):
        if keep and i >= keep and t < stamp and t < newest - window:
            freed += size(d)
            shutil.rmtree(d)
            swept += 1
        else:
            kept += 1
print(f"rjust (box): swept {swept} incremental caches older than their crate's newest build ({freed / 2**30:.1f} GiB), kept {kept}")
SWEEP
  # Less than the sweep's own count while the settled copy and worktree clones still share those extents.
  echo "rjust (box): the sweep freed $(((before - $(df -B1M --output=used "$BASE" | tail -1)) / 1024)) GiB on /work"
}

# crates/server embeds web-app/dist (include_dir!, through crates/server/dist), and its static_assets
# tests serve the SPA shell from it. rjust never syncs the laptop's dist, and a box leased with --no-app
# never builds one, so the seed's dist holds only the tracked vite.svg and `rjust test-crate oxy-server`
# failed client_route_gets_the_shell_without_an_accept_header with a 404 (2026-12-03), and fail-fast then
# skipped the other 612 tests. CI builds the real web-app for its test jobs; here a minimal shell is
# enough for the Rust tests. A real dist (build-app.sh in $BASE, copied in by seed) is left alone.
shell_stub() {
  [ ! -f web-app/dist/index.html ] || return 0
  mkdir -p web-app/dist
  cat >web-app/dist/index.html <<'HTML'
<!doctype html>
<!-- Written by scripts/crabbox/shared-box.sh: a stand-in SPA shell for Rust tests on an rjust box, where
     no web-app was built. Never deployed: rjust builds no app. -->
<html><head><meta charset="utf-8"><title>Oxygen</title></head><body><div id="root"></div></body></html>
HTML
  # oxy-server's dep-info lists each embedded file (include_dir! expands to include_bytes!), but not a file
  # that did not exist when it was built: so a build that already ran here would not notice the new
  # index.html. Touching an embedded file it does list makes cargo rebuild oxy-server once.
  touch web-app/dist/vite.svg
  echo "rjust (box): web-app/dist has no index.html (no web-app is built here); wrote a stand-in shell for the Rust tests" >&2
}

# Kill the command's whole process group when ssh's stdin closes (rjust was interrupted), so that an
# abandoned build does not keep its lease slot.
run_watched() {
  # A background job's stdin is /dev/null unless redirected, so hand the watcher ssh's stdin as fd 3.
  exec 3<&0
  setsid "$@" </dev/null &
  local pid=$! rc=0 since
  since=$(date +%s)
  (cat <&3 >/dev/null; kill -TERM -- "-$pid" 2>/dev/null) &
  local watcher=$!
  wait "$pid" || rc=$?
  kill "$watcher" 2>/dev/null || true
  [ "$rc" = 0 ] || report_oom "$since"
  return "$rc"
}

# report_oom <since>: when a recipe failed and the kernel killed a process for memory meanwhile, say so,
# because cargo reports a killed rustc or linker only as "signal: 9, SIGKILL" (see SWAP above). Any
# recipe's kill on the box counts: a link killed in another directory explains a neighbour's failure too.
report_oom() {
  local kills
  kills=$(sudo -n journalctl -k -q --no-pager --since "@$1" 2>/dev/null | grep -i 'killed process' || true)
  [ -n "$kills" ] || return 0
  {
    echo "rjust (box): the kernel ran out of memory during this recipe and killed:"
    printf '%s\n' "$kills" | sed 's/^/  /'
    echo "rjust (box): that is the box's memory, not your code; run the recipe again, or with fewer slots (RJUST_BUILD_SLOTS)"
  } >&2
}

# hold_dir <dir>, from inside it: take its busy lock shared on fd 6 until the recipe ends (gc and forget
# skip a directory whose recipe is running), stamp it, and before a new directory is seeded run gc.
hold_dir() {
  local dir=$1
  mkdir -p target
  exec 6>"$BUSY"
  flock -s 6
  # gc or forget may have renamed this directory away while this waited for the lock.
  [ "$(stat -c %i .)" = "$(stat -c %i "$dir" 2>/dev/null)" ] || die "$dir was removed by rjust forget or gc while this waited; run again"
  touch "$LAST_RUN"
  [ -d target/debug/build ] || gc "${RJUST_DISK_BUDGET_GB:-auto}" "${RJUST_IDLE_DAYS:-3}" "$dir" ||
    die "not seeding $dir: the disk is over budget (above)"
}

run() {
  local dir=$1 rel=$2 slots jobs min_free=$4 free
  slots=$(slot_count "$3")
  jobs=$(jobs_per_slot "$slots")
  shift 4
  [ "${1:-}" != "--" ] || shift
  cd "$dir" || die "no $dir"
  cd "$(pwd -P)"
  # Keep git (seed-target.py asks it for the checkout root) from walking up out of the directory.
  export GIT_CEILING_DIRECTORIES=$WT_ROOT
  [ -f Cargo.toml ] || die "$dir holds no synced tree"
  hold_dir "$dir"
  seed
  # The sync carries the laptop's mtimes. Give every file whose content the manifest knows its recorded
  # mtime back, and stamp changed ones now; otherwise cargo can call a changed crate fresh. Crabbox's
  # cargo.sh does the same after its sync.
  if [ -f target/.source-mtimes.json ]; then
    python3 "$BASE/scripts/crabbox/source-mtimes.py" apply target/.source-mtimes.json --root "$PWD" | head -n 4
  fi
  shell_stub   # after the mtimes: its touch must not be put back
  free=$(df -BG --output=avail "$BASE" | tail -1 | tr -dc 0-9)
  [ "$free" -ge "$min_free" ] ||
    echo "rjust (box): WARNING only ${free}G free on $BASE (threshold ${min_free}G); see rjust status" >&2
  # CARGO_PROFILE_DEV_DEBUG=0: the cache was built with it (scripts/crabbox/cargo.sh), and it is part of
  # cargo's profile hash, so without it nothing restored is reused.
  export CARGO_PROFILE_DEV_DEBUG=0 OXY_BUILD_SLOTS=$slots CARGO_BUILD_JOBS=$jobs
  if [ "$(cat "$SEEDED" 2>/dev/null)" = clone ]; then
    # A subcommand, not the function: run_watched starts its command with setsid, which needs a program.
    run_watched bash "${BASH_SOURCE[0]}" fixed-path "$PWD" "$rel" "$@"
  else
    cd "$rel"
    run_watched "$@"
  fi
}

# --- worktree directories: forget and gc -------------------------------------------------------------
# A directory pins what it shares with the seed: hardlinks keep a swept or rebuilt seed unit's inode, a
# reflink clone keeps its extents. So a directory nobody builds in any more is the box's disk growth, and
# deleting it is the reclaim. `rjust forget` (just wt-release runs it) deletes one directory; gc deletes the
# least recently built ones when the disk is over budget, and any idle longer than <max-days>.

# Takes the directory's busy lock exclusively, without waiting (a recipe running there holds it shared),
# and renames the directory away while still holding it, so no recipe can start in it mid-delete: one
# that was waiting for the lock finds its directory gone (run checks) and stops. The rename target is
# a dot name, which gc's glob never lists; gc removes leftovers of an interrupted delete.
evict() {
  local dir=$1 why=$2 gone
  [ -d "$dir" ] || return 0
  if [ -d "$dir/target" ]; then
    exec 9>>"$dir/$BUSY"
    if ! flock -n -x 9; then
      exec 9>&-
      echo "rjust (box): not removing $dir: a recipe is running there" >&2
      return 1
    fi
  fi
  gone=$(dirname "$dir")/.gone-$(basename "$dir")-$$
  mv "$dir" "$gone"
  exec 9>&-
  rm -rf "$gone"
  echo "rjust (box): removed $dir ($why)" >&2
}

forget() {
  local dir=${1:?usage: shared-box.sh forget <dir>}
  case $dir in "$WT_ROOT"/?*) ;; *) die "forget: $dir is not under $WT_ROOT" ;; esac
  evict "$dir" "rjust forget"
}

# disk_budget_gb <budget>: a number as it is; "auto" scales with the disk, 68% of /work's size. That was
# the fixed 300 GB of an m9gd.2xlarge's 442 GB; a c9gd.4xlarge's 950 GB gets about 645 rather than
# refusing new directories with half its disk free (2026-12-03: 329 of 300 used on a 442 GB box).
disk_budget_gb() {
  case $1 in
    auto) echo $(($(df -BG --output=size /work | tail -1 | tr -dc 0-9) * 68 / 100)) ;;
    *) echo "$1" ;;
  esac
}

# gc <budget-gb> <max-days> [<keep>]: removes only directories whose worktree no longer exists on the
# laptop (RJUST_LIVE_DIRS, the directory names of every worktree rjust's repository has, sent by rjust)
# and whose last recipe ran at least RJUST_GC_MIN_IDLE_HOURS ago (default 2): first any idle longer than
# <max-days>, then, oldest first, while /work uses more than <budget-gb>. Never <keep> (the directory
# asking), never one a recipe holds, never a live worktree's: on 2026-12-03 the budget rule alone evicted
# an agent's active slot between two of its recipes. Without RJUST_LIVE_DIRS every directory counts as
# live. Fails (exit 1) when /work is still over budget, so run() refuses to seed rather than fill the disk.
gc() {
  local budget days=$2 keep=${3:-} min_idle=$((${RJUST_GC_MIN_IDLE_HOURS:-2} * 3600)) used d age
  budget=$(disk_budget_gb "$1")
  [ -d "$WT_ROOT" ] || return 0
  rm -rf "$WT_ROOT"/.gone-*   # an interrupted evict's leftovers; nothing uses a .gone- directory
  while read -r age d; do
    [ "$d" != "$keep" ] && [ "$age" -ge "$min_idle" ] || continue
    case " ${RJUST_LIVE_DIRS-$(basename "$d")} " in *" $(basename "$d") "*) continue ;; esac
    used=$(work_used_gb)
    if [ "$age" -gt $((days * 86400)) ]; then
      evict "$d" "its worktree is gone; idle $((age / 86400)) days, over RJUST_IDLE_DAYS=$days" || true
    elif [ "$used" -gt "$budget" ]; then
      evict "$d" "its worktree is gone; /work uses ${used}G, over RJUST_DISK_BUDGET_GB=$budget; idle $((age / 3600)) h" || true
    fi
  done < <(dirs_by_idle | sort -rn)
  used=$(work_used_gb)
  [ "$used" -le "$budget" ] || {
    echo "rjust (box): /work uses ${used}G, over RJUST_DISK_BUDGET_GB=$budget, and every other directory belongs to a live worktree or ran a recipe in the last ${RJUST_GC_MIN_IDLE_HOURS:-2} h; release a slot (just wt-release removes its directory) or raise the budget" >&2
    return 1
  }
}

# What /work uses for builds, in GiB: df's used less the swap file, which is not build output and which
# would otherwise eat 16 of the budget's GB (2026-12-03: 326 GB used against 300 refused a new directory).
work_used_gb() {
  local used swap
  used=$(df -BG --output=used /work | tail -1 | tr -dc 0-9)
  swap=$(($(stat -c %s "$SWAP_FILE" 2>/dev/null || echo 0) / 1073741824))
  echo $((used - swap))
}

# "<seconds since its recipe last ran> <dir>" for each worktree directory.
dirs_by_idle() {
  local now d t
  now=$(date +%s)
  for d in "$WT_ROOT"/*/; do
    d=${d%/}
    [ -d "$d" ] || continue
    t=$(stat -c %Y "$d/$LAST_RUN" 2>/dev/null || stat -c %Y "$d")
    echo "$((now - t)) $d"
  done
}

status() {
  local slots
  slots=$(slot_count "$1")
  echo "== build lease (OXY_BUILD_SLOTS=$slots, from ${1}: $(nproc) vCPUs, $(free -g | awk '/^Mem:/ {print $2}') GiB)"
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
  echo "== worktree directories (bytes not shared with $BASE; hardlinks counted once, reflinked extents not)"
  if compgen -G "$WT_ROOT/*" >/dev/null; then
    du -sh "$BASE" "$WT_ROOT"/* 2>/dev/null
    local d now last
    now=$(date +%s)
    for d in "$WT_ROOT"/*/; do
      last=$(stat -c %Y "$d$LAST_RUN" 2>/dev/null || echo "$now")
      echo "  ${d%/}: seeded $(cat "$d$SEEDED" 2>/dev/null || echo ?), last recipe $(((now - last) / 3600)) h ago"
    done
  else
    echo "  none"
  fi
  echo "== seed ($BASE)"
  if [ -f "$WARM_MARK" ]; then cat "$WARM_MARK"; else echo "  as restored from the build cache: $(cat "$BASE/target/.crabbox-cache.json" 2>/dev/null || echo none)"; fi
  echo "== disk and memory"
  df -h "$BASE" | tail -1
  free -g | sed -n '1,3p'
  echo "swap: $(swapon --show=NAME,SIZE,USED --noheadings 2>/dev/null | tr '\n' ' ' | sed 's/ *$//' | grep . || echo none), vm.swappiness=$(cat /proc/sys/vm/swappiness)"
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
  warm-held) warm_held "$@" ;;
  sweep-units) sweep_units "$@" ;;   # the sweep alone, on $BASE (shared-box.test.py)
  seed-dir) cd "${1:?usage: shared-box.sh seed-dir <dir>}" && mkdir -p target && seed ;;   # run's seeding alone (shared-box.test.py)
  fixed-path) in_fixed_path "$@" ;;
  fixed-path-inner) fixed_path_inner "$@" ;;
  forget) forget "$@" ;;
  gc) gc "$@" ;;
  slots) slot_count "${1:?usage: shared-box.sh slots <slots>}" ;;
  jobs) jobs_per_slot "$(slot_count "${1:?usage: shared-box.sh jobs <slots>}")" ;;
  ensure-swap) own_dir "$RJ_ROOT" && ensure_swap ;;
  *) die "unknown command $cmd" ;;
esac
