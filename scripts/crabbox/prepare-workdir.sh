#!/usr/bin/env bash
# Lives in scripts/crabbox/. Runs on the box via `crabbox run --no-sync --script`, BEFORE the first sync.
# Usage: prepare-workdir.sh [<target-build url> <target-incremental url> <cargo-home url>] [--images <images url>]
#
# 1. Pins the build path. Crabbox puts the tree at /work/crabbox/<lease>/oxygen-internal, so the path
#    differs on every box, and rustc's incremental caches are tied to the absolute path they were built
#    at: measured 2026-11-29, a one-line edit in crates/composition/config-loader rebuilt its 35 dependent crates in 21 s at
#    the path the artifacts were built at and in 202 s at another path. So the build always happens at
#    /work/oxygen-internal and the lease directory becomes a symlink to it. Cargo and rustc resolve the
#    working directory with getcwd(), which returns the fixed path; Crabbox keeps syncing to the lease
#    path and writes through the symlink.
# 2. Puts that path on the instance's local NVMe disk when it has one (m9gd in .crabbox.yaml). The root
#    volume is gp3 at 125 MB/s, and restoring 16 GB onto it takes over two minutes. The disk is mounted
#    at /work, not at the build path, so that directories beside the build path (rjust's worktree
#    directories, /work/wt) share its filesystem and can be hardlink-seeded from it. The build path,
#    and so the incremental caches, are unchanged.
# 3. With three presigned GET URLs (made on the laptop by up.sh), starts restoring the build cache in the
#    background: target/ into the fixed path, the cargo registry and git databases into ~/.cargo. The box
#    never holds an AWS credential.
# 3b. With `--images <url>` (up.sh --airhouse, when the archive of the Airhouse images exists in the bucket),
#    downloads that archive to /work/.images-parts/images.tar.zst as a unit of its own, the same way. Docker is not installed
#    yet, so it only downloads; prefetch-images.sh loads it. Independent of the cache URLs.
# 4. When up.sh put a copy of setup-box.sh at the top of this script (see up.sh), starts it in the
#    background too. The tree is not on the box yet, so it cannot be run from there.
# Both background jobs keep running after this script returns, while the next run syncs the tree.
# wait-restore.sh and setup-box.sh wait for them. They run as transient system services (detach, below),
# not as `setsid nohup` children of this run's ssh session: see detach for why.
set -euo pipefail
PINNED=/work/oxygen-internal
RESTORE=/tmp/crabbox-restore

# The first unused instance-store disk, or nothing. EBS volumes report "Amazon Elastic Block Store".
local_disk() {
  lsblk -dn -o NAME,MODEL | awk '/Instance Storage/ {print $1}' | while read -r name; do
    [ -n "$(lsblk -n -o MOUNTPOINTS "/dev/$name" | tr -d '[:space:]')" ] || { echo "/dev/$name"; break; }
  done
}

pin() {
  local lease_dir=$PWD disk
  if [ -L "$lease_dir" ]; then
    [ "$(readlink -f "$lease_dir")" = "$PINNED" ] || { echo "$lease_dir is a symlink, but not to $PINNED" >&2; exit 1; }
    echo "workdir already pinned to $PINNED"
    return
  fi
  [ ! -e "$PINNED" ] || { echo "$PINNED exists but $lease_dir is not a symlink to it; stop this lease and start a new one" >&2; exit 1; }
  cd /
  disk=$(local_disk)
  if [ -n "$disk" ]; then
    # XFS with reflink, so rjust can give every worktree directory a copy-on-write clone of the seed's
    # target/ (shared-box.sh, "THE FIXED PATH"). No discard: formatting takes seconds. Nothing here
    # survives the box. ext4 (lazy init, no discard) where mkfs.xfs is missing; rjust then hardlinks.
    if command -v mkfs.xfs >/dev/null; then
      sudo mkfs.xfs -q -f -K -m reflink=1 "$disk"
    else
      sudo mkfs.ext4 -q -F -m 0 -E lazy_itable_init=1,lazy_journal_init=1,nodiscard "$disk"
    fi
    # /work already holds Crabbox's workroot, this lease directory included: copy it onto the disk
    # first, then mount the disk over /work. This script's own cwd is / by now.
    local staging=/mnt/crabbox-local-disk
    sudo mkdir -p "$staging"
    sudo mount -o noatime "$disk" "$staging"
    [ ! -d "$staging/lost+found" ] || sudo rmdir "$staging/lost+found"   # ext4 only
    sudo cp -a /work/. "$staging/"
    sudo umount "$staging"
    sudo mount -o noatime "$disk" /work
    sudo mkdir -p "$PINNED"
    sudo chown "$(id -u):$(id -g)" "$PINNED"
    echo "pinned to $PINNED on local disk $disk (mounted at /work)"
  else
    # /work is owned by root.
    sudo mkdir -p "$PINNED"
    sudo chown "$(id -u):$(id -g)" "$PINNED"
    echo "pinned to $PINNED on the root volume (no local disk on this instance type)"
  fi
  # The lease directory holds only .crabbox/scripts (this script) so far, and it is dropped, not moved:
  # into an empty directory Crabbox's first sync is one tar stream (29 s measured); into a directory
  # that holds anything it is rsync file by file (54 to 62 s).
  # A lease that was synced before this script ran keeps its tree: Crabbox would not send it again.
  [ ! -e "$lease_dir/Cargo.toml" ] || cp -a "$lease_dir/." "$PINNED/"
  rm -rf "$lease_dir"
  ln -s "$PINNED" "$lease_dir"
}

# detach <unit> <log> <pidfile> <cmd...>: run <cmd> as this user in a transient system service, so that
# it outlives this ssh session and whatever Crabbox tears down after the run.
# Why not `setsid nohup ... &`, which this script used until 2026-12-02: on a lease that day (Ubuntu
# 26.04, systemd 259, crabbox 0.84) both jobs started that way were gone before the prepare run's ssh
# session closed 5 s later, with empty logs and no status, so wait-restore.sh refused the box. The same
# start survived every later probe on that box (a fresh session, a multiplexed one, `crabbox run
# --script`, an ssh client killed with -9), so the killer was not pinned down; a system service is
# outside every session's cgroup, which is what a scope or session teardown kills.
# The pid file gets the service's main pid ("done" if it already ended), so the waiters' `kill -0` loop
# works as before.
detach() {
  local unit=$1 log=$2 pidfile=$3 pid
  shift 3
  sudo systemctl reset-failed "$unit" 2>/dev/null || true
  # systemd opens <log> as root before switching user. Never pre-create it as this user: in sticky /tmp,
  # fs.protected_regular refuses root an O_CREAT open of another user's file, and the unit would fail
  # to start. Left to systemd, the log is root-owned and world-readable, which is all the waiters need.
  sudo systemd-run --quiet --collect --unit="$unit" --uid="$(id -u)" --gid="$(id -g)" \
    --working-directory=/ --setenv=HOME="$HOME" --setenv=PATH="$PATH" \
    -p StandardInput=null -p StandardOutput=truncate:"$log" -p StandardError=inherit "$@"
  pid=$(systemctl show -p MainPID --value "$unit" 2>/dev/null || true)
  [ -n "$pid" ] && [ "$pid" != 0 ] || pid="done"
  echo "$pid" >"$pidfile"
}

ensure_tools() {
  command -v zstd >/dev/null && command -v curl >/dev/null || {
    # Timeouts as in setup-box.sh: a stalled mirror connection otherwise hangs apt-get for many minutes.
    sudo apt-get -o Acquire::http::Timeout=30 -o Acquire::Retries=2 update -qq &&
      sudo DEBIAN_FRONTEND=noninteractive apt-get -o Acquire::http::Timeout=30 -o Acquire::Retries=2 \
        install -y -qq --no-install-recommends zstd curl
  }
}

# The range download both background units use (the restore and the images archive).
write_fetch_lib() {
  cat >/tmp/crabbox-fetch.sh <<'FETCH_LIB'
# The bucket is in Oregon and the box in Singapore. One curl stream between them carries about 20 MiB/s;
# sixteen byte ranges of the same object together carried 280 MiB/s (measured 2026-12-03: a 3.9 GiB
# archive in 14 s). So each archive is fetched as RANGES parallel ranges onto the local disk, the
# total is checked against the object's size, and it is unpacked from there.
# --retry-all-errors also retries a failed name lookup, which plain --retry does not. A range is a
# file of its own, so a retried range starts that file again; a size that does not add up fails closed.
RANGES=16
PARTS=${PARTS:-/work/.restore-parts}
get() { curl -fsS --retry 3 --retry-all-errors --retry-delay 2 "$@"; }
# fetch <url> <name> <sink command...>: the object, fetched in ranges, then piped into the sink's stdin.
# TAG prefixes the messages (the restore unit sets restore, the images unit images).
untar() { zstd -d | tar -x -C "$1"; }
fetch() {
  local url=$1 name=$2 dir=$PARTS/$2 size part i from to pid got rc=0 pids=()
  shift 2
  size=$(get -r 0-0 -D - -o /dev/null "$url" | tr -d '\r' | sed -n 's#^[Cc]ontent-[Rr]ange: bytes 0-0/##p')
  if ! [[ $size =~ ^[0-9]+$ ]] || ! mkdir -p "$dir" 2>/dev/null; then
    # No size from the bucket, or nowhere to put the ranges: one stream, as before 2026-12-03. A retry
    # after part of the body was written repeats bytes into the pipe, and zstd or tar then fail.
    echo "${TAG:-restore}: $name as one stream"
    get "$url" | "$@"
    return
  fi
  part=$(((size + RANGES - 1) / RANGES))
  for ((i = 0; i < RANGES; i++)); do
    from=$((i * part))
    [ "$from" -lt "$size" ] || break
    to=$((from + part - 1))
    [ "$to" -lt "$size" ] || to=$((size - 1))
    get -r "$from-$to" -o "$dir/$(printf %02d "$i")" "$url" &
    pids+=($!)
  done
  for pid in "${pids[@]}"; do wait "$pid" || rc=1; done
  got=$(stat -c %s "$dir"/* 2>/dev/null | awk '{s += $1} END {print s + 0}')
  if [ "$rc" != 0 ] || [ "$got" != "$size" ]; then
    echo "${TAG:-restore}: $name: the ranges did not all arrive (rc=$rc, $got of $size bytes)"
    rm -rf "$dir"
    return 1
  fi
  echo "${TAG:-restore}: $name downloaded, $((size / 1048576)) MiB at $((SECONDS - start))s"
  cat "$dir"/* | "$@" || rc=1
  rm -rf "$dir"
  return "$rc"
}
# wait_for_host <url>: name lookup can fail for the first minute after boot (2026-12-03: three "Could not
# resolve host" for the bucket while the box was joining the private network). Wait for it, at most 60 s.
wait_for_host() {
  local host=${1#https://} waited=0
  host=${host%%/*}
  until getent hosts "$host" >/dev/null; do
    if [ "$waited" -ge 60 ]; then
      echo "${TAG:-restore}: $host still does not resolve after ${waited}s; giving up (DNS on the box, not the cache)"
      return 1
    fi
    echo "${TAG:-restore}: waiting for $host to resolve (${waited}s so far)"
    sleep 5
    waited=$((waited + 5))
  done
}
FETCH_LIB
}

start_restore() {
  if [ -e "$RESTORE.pid" ] || [ -d "$PINNED/target" ]; then
    echo "not restoring: this box already has a target/ or a restore was started"
    return
  fi
  ensure_tools
  mkdir -p "$HOME/.cargo"
  cat >"$RESTORE.sh" <<'RESTORE_SCRIPT'
#!/usr/bin/env bash
# Written by prepare-workdir.sh. Args: <target-build url> <target-incremental url> <cargo-home url>
set -uo pipefail
# A kill would otherwise leave an empty log and no status, which reads as "never started".
trap 'echo "restore: killed by a signal after $((SECONDS - ${start:-SECONDS}))s"; echo failed >/tmp/crabbox-restore.status; exit 1' TERM HUP INT
# fetch and wait_for_host: /tmp/crabbox-fetch.sh, written by start_downloads below, shared with the images download.
. /tmp/crabbox-fetch.sh
start=$SECONDS
# A second run of this unit (a service restart) would extract over the first run's half-done target/.
# Nothing should restart it any more (setup-box.sh stops needrestart doing so); if something does, fail
# with a reason rather than trust that tree.
if [ -e /tmp/crabbox-restore.started ]; then
  echo "restore: started a second time (the unit was restarted); not extracting over a partial target/"
  echo failed >/tmp/crabbox-restore.status
  exit 1
fi
: >/tmp/crabbox-restore.started
wait_for_host "$1" || { echo failed >/tmp/crabbox-restore.status; exit 1; }
fetch "$1" target-build untar /work/oxygen-internal & a=$!
fetch "$2" target-incremental untar /work/oxygen-internal & b=$!
fetch "$3" cargo-home untar "$HOME/.cargo" & c=$!
rc=0
for pid in $a $b $c; do wait "$pid" || rc=1; done
echo "restore finished rc=$rc in $((SECONDS - start))s: $(du -sh /work/oxygen-internal/target 2>/dev/null | cut -f1) in target/"
if [ "$rc" = 0 ]; then echo ok >/tmp/crabbox-restore.status; else echo failed >/tmp/crabbox-restore.status; fi
RESTORE_SCRIPT
  # Where the restore keeps the byte ranges it downloads, on the same disk as the build directory.
  sudo mkdir -p /work/.restore-parts && sudo chown "$(id -u):$(id -g)" /work/.restore-parts
  detach crabbox-restore "$RESTORE.log" "$RESTORE.pid" bash "$RESTORE.sh" "$@"
  echo "restoring the build cache in the background (pid $(cat "$RESTORE.pid"), unit crabbox-restore, log $RESTORE.log)"
}

# The Airhouse images, as one archive (prefetch-images.sh, "THE ARCHIVE"): downloaded here, loaded later.
# Its status is /tmp/crabbox-images.status (ok or failed), which prefetch-images.sh start reads. Never
# fails the lease: without the archive prefetch-images.sh pulls, as it always has.
start_images() {
  [ ! -e /tmp/crabbox-images.pid ] || { echo "not downloading the images: this box already started it"; return; }
  ensure_tools || { echo "images: could not install zstd and curl; the images will be pulled"; return; }
  cat >/tmp/crabbox-images.sh <<'IMAGES_SCRIPT'
#!/usr/bin/env bash
# Written by prepare-workdir.sh. Args: <images url>
set -uo pipefail
trap 'echo "images: killed by a signal"; echo failed >/tmp/crabbox-images.status; exit 1' TERM HUP INT
TAG=images
PARTS=/work/.images-parts/ranges
. /tmp/crabbox-fetch.sh
start=$SECONDS
archive=/work/.images-parts/images.tar.zst
sink() { cat >"$1"; }
rm -f "$archive" "$archive.part"
if wait_for_host "$1" && fetch "$1" images sink "$archive.part" && [ -s "$archive.part" ] && mv "$archive.part" "$archive"; then
  echo ok >/tmp/crabbox-images.status
  echo "images: archive on disk after $((SECONDS - start))s: $(du -h "$archive" | cut -f1)"
else
  rm -f "$archive.part"
  echo failed >/tmp/crabbox-images.status
  echo "images: no archive after $((SECONDS - start))s; the images will be pulled"
fi
IMAGES_SCRIPT
  sudo mkdir -p /work/.images-parts && sudo chown "$(id -u):$(id -g)" /work/.images-parts
  rm -f /tmp/crabbox-images.status
  detach crabbox-images /tmp/crabbox-images.log /tmp/crabbox-images.pid bash /tmp/crabbox-images.sh "$1"
  echo "downloading the Airhouse images in the background (pid $(cat /tmp/crabbox-images.pid), unit crabbox-images, log /tmp/crabbox-images.log)"
}

start_setup() {
  if [ ! -f /tmp/crabbox-setup-box.sh ] || [ -e /tmp/crabbox-setup.pid ]; then
    return
  fi
  detach crabbox-setup /tmp/crabbox-setup.log /tmp/crabbox-setup.pid env CRABBOX_SETUP_IN_BACKGROUND=1 bash -c \
    'trap "echo setup-box: killed by a signal; echo failed >/tmp/crabbox-setup.status; exit 1" TERM HUP INT
     if bash /tmp/crabbox-setup-box.sh; then echo ok >/tmp/crabbox-setup.status; else echo failed >/tmp/crabbox-setup.status; fi'
  echo "installing the toolchain in the background (pid $(cat /tmp/crabbox-setup.pid), unit crabbox-setup, log /tmp/crabbox-setup.log)"
}

main() {
  local images_url=""
  if [ "${1:-}" = --images ] || [ "${*: -2:1}" = --images ]; then
    images_url=${*: -1}
    set -- "${@:1:$(($# - 2))}"
  fi
  pin
  if [ "$#" = 3 ] || [ -n "$images_url" ]; then write_fetch_lib; fi
  if [ "$#" = 3 ]; then
    start_restore "$@"
  elif [ "$#" != 0 ]; then
    echo "usage: prepare-workdir.sh [<target-build url> <target-incremental url> <cargo-home url>] [--images <images url>]" >&2
    exit 1
  fi
  if [ -n "$images_url" ]; then start_images "$images_url"; fi
  start_setup
  # up.sh reads this line: what the artifacts on this box were built from, if a cache was restored earlier.
  if [ -f "$PINNED/target/.crabbox-cache.json" ]; then
    echo "CRABBOX_BOX_STATE $(cat "$PINNED/target/.crabbox-cache.json")"
  else
    echo "CRABBOX_BOX_STATE {}"
  fi
}

# One function call, so bash has read the whole script before it moves the directory the script is in.
main "$@"
exit
