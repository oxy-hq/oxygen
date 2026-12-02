#!/usr/bin/env bash
# Lives in scripts/crabbox/. Runs on the box via `crabbox run --no-sync --script`, BEFORE the first sync.
# Usage: prepare-workdir.sh [<target-build url> <target-incremental url> <cargo-home url>]
#
# 1. Pins the build path. Crabbox puts the tree at /work/crabbox/<lease>/oxygen-internal, so the path
#    differs on every box, and rustc's incremental caches are tied to the absolute path they were built
#    at: measured 2026-11-29, a one-line edit in crates/core rebuilt its 35 dependent crates in 21 s at
#    the path the artifacts were built at and in 202 s at another path. So the build always happens at
#    /work/oxygen-internal and the lease directory becomes a symlink to it. Cargo and rustc resolve the
#    working directory with getcwd(), which returns the fixed path; Crabbox keeps syncing to the lease
#    path and writes through the symlink.
# 2. Puts that path on the instance's local NVMe disk when it has one (m8gd in .crabbox.yaml). The root
#    volume is gp3 at 125 MB/s, and restoring 16 GB onto it takes over two minutes. The disk is mounted
#    at /work, not at the build path, so that directories beside the build path (rjust's worktree
#    directories, /work/wt) share its filesystem and can be hardlink-seeded from it. The build path,
#    and so the incremental caches, are unchanged.
# 3. With three presigned GET URLs (made on the laptop by up.sh), starts restoring the build cache in the
#    background: target/ into the fixed path, the cargo registry and git databases into ~/.cargo. The box
#    never holds an AWS credential.
# 4. When up.sh put a copy of setup-box.sh at the top of this script (see up.sh), starts it in the
#    background too. The tree is not on the box yet, so it cannot be run from there.
# Both background jobs keep running after this script returns, while the next run syncs the tree.
# wait-restore.sh and setup-box.sh wait for them.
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
    # Lazy init and no discard: formatting 474 GB takes about 2 s this way. Nothing here survives the box.
    sudo mkfs.ext4 -q -F -m 0 -E lazy_itable_init=1,lazy_journal_init=1,nodiscard "$disk"
    # /work already holds Crabbox's workroot, this lease directory included: copy it onto the disk
    # first, then mount the disk over /work. This script's own cwd is / by now.
    local staging=/mnt/crabbox-local-disk
    sudo mkdir -p "$staging"
    sudo mount -o noatime "$disk" "$staging"
    sudo rmdir "$staging/lost+found"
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

start_restore() {
  if [ -e "$RESTORE.pid" ] || [ -d "$PINNED/target" ]; then
    echo "not restoring: this box already has a target/ or a restore was started"
    return
  fi
  command -v zstd >/dev/null && command -v curl >/dev/null || {
    # Timeouts as in setup-box.sh: a stalled mirror connection otherwise hangs apt-get for many minutes.
    sudo apt-get -o Acquire::http::Timeout=30 -o Acquire::Retries=2 update -qq &&
      sudo DEBIAN_FRONTEND=noninteractive apt-get -o Acquire::http::Timeout=30 -o Acquire::Retries=2 \
        install -y -qq --no-install-recommends zstd curl
  }
  mkdir -p "$HOME/.cargo"
  cat >"$RESTORE.sh" <<'RESTORE_SCRIPT'
#!/usr/bin/env bash
# Written by prepare-workdir.sh. Args: <target-build url> <target-incremental url> <cargo-home url>
set -uo pipefail
fetch() { curl -fsS --retry 2 "$2" | zstd -d | tar -x -C "$1"; }
start=$SECONDS
fetch /work/oxygen-internal "$1" & a=$!
fetch /work/oxygen-internal "$2" & b=$!
fetch "$HOME/.cargo" "$3" & c=$!
rc=0
for pid in $a $b $c; do wait "$pid" || rc=1; done
echo "restore finished rc=$rc in $((SECONDS - start))s: $(du -sh /work/oxygen-internal/target 2>/dev/null | cut -f1) in target/"
if [ "$rc" = 0 ]; then echo ok >/tmp/crabbox-restore.status; else echo failed >/tmp/crabbox-restore.status; fi
RESTORE_SCRIPT
  # setsid + nohup: it must survive the end of this SSH session.
  setsid nohup bash "$RESTORE.sh" "$@" >"$RESTORE.log" 2>&1 </dev/null &
  echo $! >"$RESTORE.pid"
  echo "restoring the build cache in the background (pid $(cat "$RESTORE.pid"), log $RESTORE.log)"
}

start_setup() {
  if [ ! -f /tmp/crabbox-setup-box.sh ] || [ -e /tmp/crabbox-setup.pid ]; then
    return
  fi
  CRABBOX_SETUP_IN_BACKGROUND=1 setsid nohup bash -c \
    'if bash /tmp/crabbox-setup-box.sh; then echo ok >/tmp/crabbox-setup.status; else echo failed >/tmp/crabbox-setup.status; fi' \
    >/tmp/crabbox-setup.log 2>&1 </dev/null &
  echo $! >/tmp/crabbox-setup.pid
  echo "installing the toolchain in the background (pid $(cat /tmp/crabbox-setup.pid), log /tmp/crabbox-setup.log)"
}

main() {
  pin
  if [ "$#" = 3 ]; then
    start_restore "$@"
  elif [ "$#" != 0 ]; then
    echo "usage: prepare-workdir.sh [<target-build url> <target-incremental url> <cargo-home url>]" >&2
    exit 1
  fi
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
