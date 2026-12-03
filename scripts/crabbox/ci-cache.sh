#!/usr/bin/env bash
# Runs on a GitHub Actions runner (.github/workflows/crabbox-cache.yaml), from the repo root. Builds the
# Crabbox build cache the way refresh-cache.sh does on a box, so that a box restoring it compiles nothing
# at the commit it was built from, and publishes it with the job's AWS role.
#
#   ci-cache.sh plan                                   decide cold or incremental; key=value lines on stdout
#   ci-cache.sh restore <base prefix>                  unpack that cache as the starting point
#   ci-cache.sh build <out dir>                        build in the box's image and layout, pack into <out dir>
#   ci-cache.sh publish <out dir> <prefix> <cold_built_at>   upload, point latest.json at it, prune
#
# THE BOX'S LAYOUT, EXACTLY. A cached artifact is reused only where cargo's hashes and the absolute paths
# recorded in target/ match the box (internal-docs/rust-build-performance.md, "Environment traps"):
#   - the box's OS: Ubuntu 26.04 arm64 (the AMI Crabbox launches, ubuntu-resolute-26.04-arm64-server),
#     here as the ubuntu:26.04 image; the runner itself is 24.04;
#   - the tree at /work/oxygen-internal and the toolchain and ~/.cargo of user crabbox at /home/crabbox;
#   - the box's own scripts: setup-box.sh, build-app.sh (cargo.sh: CARGO_PROFILE_DEV_DEBUG=0,
#     incremental on, no sccache, nothing stripped) and pack-cache.sh;
#   - none of the runner's environment: crates/server/build.rs reruns on GITHUB_SHA and friends.
# CI's own cargo cache cannot stand in for this: CARGO_INCREMENTAL=0, STRIP=symbols and sccache each
# change the hashes, and rust-cache drops the workspace crates, the part that goes stale.
#
# NO CREDENTIAL IN THE BUILD. The build runs third-party build scripts and proc macros, so it runs in a
# container that sees /work, /home/crabbox and /out and nothing of the runner: not the AWS role this
# job holds, not the OIDC token. The one exception is the GitHub App token for the private git
# dependencies, given to `cargo fetch` alone, in an exec of its own, through the environment only.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
# shellcheck source=scripts/crabbox/lib.sh
. scripts/crabbox/lib.sh

BASE=${CACHE_WORK:-${RUNNER_TEMP:-/tmp}/crabbox-cache}   # host side of /work and /home/crabbox
IMAGE=${CACHE_IMAGE:-ubuntu:26.04}
CONTAINER=crabbox-cache-build
COLD_AFTER_DAYS=${CACHE_COLD_AFTER_DAYS:-7}
# Also start cold when the cache this build would stand on has a target-build archive this large. Each
# incremental cache carries the units earlier pushes compiled and no later one uses, so the archive grows
# with every push (pack-cache.sh prunes target/debug/incremental, not these). pack-cache.sh refuses an
# archive of 5 GB, the most a presigned PUT takes: on 2026-12-03, 21 hours and some 30 caches into a
# chain, target-build went from 4.84 GB to 5.16 GB in one push, and no cache was published for any push
# after it. One push has added up to 0.3 GB, so the line is drawn 0.5 GB below the limit.
COLD_ABOVE_BYTES=${CACHE_COLD_ABOVE_BYTES:-4500000000}
s3=s3://$CRABBOX_CACHE_BUCKET

die() { echo "ci-cache: $*" >&2; exit 1; }
now() { date -u +%Y-%m-%dT%H:%M:%SZ; }
# epoch <YYYY-MM-DDTHH:MM:SSZ>: seconds since 1970, with GNU date (the runner) or BSD date (a laptop).
epoch() { date -u -d "$1" +%s 2>/dev/null || date -j -u -f %Y-%m-%dT%H:%M:%SZ "$1" +%s; }

# archive_too_large <cache prefix>: prints why the next cache must start cold when that cache's
# target-build archive has reached COLD_ABOVE_BYTES, and nothing otherwise (or when its size cannot be read).
archive_too_large() {
  local size
  size=$(aws s3api head-object --region "$CRABBOX_REGION" --bucket "$CRABBOX_CACHE_BUCKET" \
    --key "$1/target-build.tar.zst" --query ContentLength --output text 2>/dev/null) || size=0
  case $size in '' | *[!0-9]*) size=0 ;; esac
  [ "$size" -lt "$COLD_ABOVE_BYTES" ] ||
    echo "the previous cache's target-build archive is $size bytes, within reach of the 5 GB one upload takes"
}

plan() {
  local commit current reason="" age
  commit=$(git rev-parse HEAD)
  current=$(cache_latest)
  if [ "${CACHE_COLD:-}" = true ] || [ "${CACHE_COLD:-}" = 1 ]; then
    reason="a cold build was asked for"
  elif [ -z "$current" ]; then
    reason="there is no cache yet"
  elif [ "$(json_field "$current" rust_key)" != "$(rust_key)" ]; then
    reason="the cache was built with Rust $(json_field "$current" rust_key), this tree uses $(rust_key)"
  elif [ -z "$(json_field "$current" cold_built_at)" ]; then
    reason="the cache does not say when its chain started (made before cold_built_at existed)"
  else
    age=$(($(date -u +%s) - $(epoch "$(json_field "$current" cold_built_at)")))
    [ "$age" -lt $((COLD_AFTER_DAYS * 86400)) ] ||
      reason="the chain of incremental caches started $((age / 86400)) days ago"
    [ -n "$reason" ] || reason=$(archive_too_large "$(json_field "$current" prefix)")
  fi
  echo "prefix=$CRABBOX_CACHE_ROOT/$(date -u +%Y%m%dT%H%M%SZ)-${commit:0:9}"
  if [ -n "$reason" ]; then
    echo "mode=cold"
    echo "cold_built_at=$(now)"
    echo "base_prefix="
    echo "ci-cache: cold build: $reason" >&2
  else
    echo "mode=incremental"
    echo "cold_built_at=$(json_field "$current" cold_built_at)"
    echo "base_prefix=$(json_field "$current" prefix)"
    echo "ci-cache: incremental build on $(json_field "$current" prefix) (commit $(json_field "$current" commit | cut -c1-9))" >&2
  fi
}

# The previous cache, unpacked where the box's restore puts it (prepare-workdir.sh): target/ into the
# build path, the cargo registry and git databases into ~/.cargo.
restore() {
  local base=${1:?usage: ci-cache.sh restore <base prefix>} start=$SECONDS archive dest pids=() pid
  mkdir -p "$BASE/work/oxygen-internal" "$BASE/home/.cargo"
  [ ! -e "$BASE/work/oxygen-internal/target" ] || die "$BASE/work/oxygen-internal/target already exists"
  for archive in $CRABBOX_CACHE_ARCHIVES; do
    case $archive in cargo-home) dest=$BASE/home/.cargo ;; *) dest=$BASE/work/oxygen-internal ;; esac
    (aws s3 cp --region "$CRABBOX_CACHE_REGION" --only-show-errors "$s3/$base/$archive.tar.zst" - | zstd -d -q | tar -x -C "$dest") &
    pids+=($!)
  done
  for pid in "${pids[@]}"; do wait "$pid" || die "restoring $base failed"; done
  echo "restored $base in $((SECONDS - start))s: $(du -sh "$BASE/work/oxygen-internal/target" | cut -f1) in target/"
}

# box <user> <cmd>: run a shell command in the build container, in the build path. As user crabbox it
# gets a box's environment and nothing of the runner's.
box() {
  local user=$1
  shift
  docker exec -u "$user" -w /work/oxygen-internal \
    -e HOME="$([ "$user" = root ] && echo /root || echo /home/crabbox)" -e USER="$user" -e LANG=C.UTF-8 \
    "$CONTAINER" bash -c "$*"
}

build() {
  local out=${1:?usage: ci-cache.sh build <out dir>} commit start uid
  commit=$(git rev-parse HEAD)
  uid=$(id -u)
  mkdir -p "$BASE/work/oxygen-internal" "$BASE/home" "$out"
  out=$(cd "$out" && pwd -P)
  # The tree as a box gets it: the tracked files. Which mtimes they carry does not matter, since cargo.sh
  # gives every file whose content the manifest knows its recorded mtime back (source-mtimes.py), but
  # they must all DIFFER. git archive stamps every file with the commit time, and for a package whose
  # build script declares no rerun-if-changed (workspace-hack's) cargo fingerprints "the newest file in
  # the package" by mtime AND name: on a tie the name comes from the directory listing order, which
  # differs between this runner's filesystem and a box's. Measured on a box restored from a check run:
  # "1796212197.000000000s (src/lib.rs)" here, "(Cargo.toml)" there, and all 91 workspace crates
  # rebuilt. So each path gets the commit time plus its index in sorted order, in nanoseconds.
  git archive --format=tar HEAD | tar -x -C "$BASE/work/oxygen-internal"
  # Only what git archive wrote (files and directories, from git itself): in an incremental build the
  # restored target/ is already there and keeps its own mtimes.
  git ls-tree -r -t -z --name-only HEAD |
    python3 -c '
import os, sys
root, base = sys.argv[1], int(sys.argv[2]) * 1_000_000_000
paths = sorted(p for p in sys.stdin.buffer.read().decode().split("\0") if p)
for i, p in enumerate(paths):
    os.utime(os.path.join(root, p), ns=(base + i, base + i), follow_symlinks=False)
print(f"gave {len(paths)} paths distinct mtimes")' "$BASE/work/oxygen-internal" "$(git log -1 --format=%ct HEAD)"

  docker rm -f "$CONTAINER" >/dev/null 2>&1 || true
  docker run -d --init --name "$CONTAINER" \
    -v "$BASE/work:/work" -v "$BASE/home:/home/crabbox" -v "$out:/out" "$IMAGE" sleep infinity >/dev/null
  # shellcheck disable=SC2064  # expand now: the trap must remove this container
  trap "docker rm -f $CONTAINER >/dev/null 2>&1 || true" EXIT
  # shellcheck disable=SC2016  # expanded in the container
  echo "==> $(box root '. /etc/os-release && echo "$PRETTY_NAME"') in $IMAGE"

  # User crabbox, as on a box: a non-root user with passwordless sudo, home /home/crabbox. The runner's
  # uid, so that what the container writes to the bind mounts belongs to the runner's user too.
  # zstd: pack-cache.sh packs with it; on a box prepare-workdir.sh installs it for the restore.
  box root "apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends sudo ca-certificates curl zstd >/dev/null &&
    useradd -o -M -d /home/crabbox -s /bin/bash -u $uid crabbox &&
    echo 'crabbox ALL=(ALL) NOPASSWD:ALL' >/etc/sudoers.d/crabbox"

  start=$SECONDS
  box crabbox "CRABBOX_SETUP_NO_DOCKER=1 bash scripts/crabbox/setup-box.sh"
  echo "setup-box took $((SECONDS - start))s"

  # The private oxy-hq dependencies need a credential to fetch, so they are fetched here, with it, and
  # the build after this runs offline from what landed in ~/.cargo. --target: the box's platform only.
  [ -n "${GH_TOKEN:-}" ] || die "GH_TOKEN is not set; cargo cannot fetch the private git dependencies"
  start=$SECONDS
  # shellcheck disable=SC2016  # $1 and $GH_TOKEN are the helper's own, expanded by git in the container
  docker exec -u crabbox -w /work/oxygen-internal -e HOME=/home/crabbox -e GH_TOKEN \
    -e GIT_CONFIG_COUNT=1 -e GIT_CONFIG_KEY_0=credential.https://github.com.helper \
    -e GIT_CONFIG_VALUE_0='!f() { test "$1" = get || exit 0; echo username=x-access-token; echo "password=$GH_TOKEN"; }; f' \
    "$CONTAINER" bash -c '. "$HOME/.cargo/env" && cargo fetch --locked --target aarch64-unknown-linux-gnu'
  echo "cargo fetch took $((SECONDS - start))s"

  # The box's own build and pack: pnpm install, the web build, cargo.sh build -p oxy-server; then
  # pack-cache.sh checks that one more build compiles nothing, records the source mtimes and packs.
  box crabbox "CARGO_NET_OFFLINE=true bash scripts/crabbox/build-app.sh"
  box crabbox "CARGO_NET_OFFLINE=true bash scripts/crabbox/pack-cache.sh $commit $(rust_key) $(private_git_key) $(cargo_lock_key) \
    file:///out/target-build.tar.zst file:///out/target-incremental.tar.zst file:///out/cargo-home.tar.zst"
  box crabbox "cat target/.crabbox-cache.json" >"$out/crabbox-cache.json"
  ls -l "$out"
}

publish() {
  local out=${1:?usage: ci-cache.sh publish <out dir> <prefix> <cold_built_at>} prefix=${2:?} cold=${3:?}
  local commit archive rc=0 current
  commit=$(git rev-parse HEAD)
  for archive in $CRABBOX_CACHE_ARCHIVES; do
    [ -s "$out/$archive.tar.zst" ] || die "$out/$archive.tar.zst is missing"
    aws s3 cp --region "$CRABBOX_CACHE_REGION" --only-show-errors "$out/$archive.tar.zst" "$s3/$prefix/$archive.tar.zst"
  done
  for archive in $CRABBOX_CACHE_ARCHIVES; do
    aws s3api head-object --region "$CRABBOX_CACHE_REGION" --bucket "$CRABBOX_CACHE_BUCKET" --key "$prefix/$archive.tar.zst" >/dev/null ||
      die "$prefix/$archive.tar.zst is not in the bucket after its upload; latest.json is unchanged"
  done
  publish_latest "$(latest_entry "$prefix" "$commit" "$cold")" "$commit" || rc=$?
  case $rc in
    0) echo "latest.json -> $prefix" ;;
    2) ;;
    *) die "could not update latest.json; it is unchanged" ;;
  esac
  current=$(prune_old_caches)
  echo "up.sh now restores ${current:-whatever latest.json names}"
}

cmd=${1:-}
[ "$#" -eq 0 ] || shift
case $cmd in
  plan) plan "$@" ;;
  restore) restore "$@" ;;
  build) build "$@" ;;
  publish) publish "$@" ;;
  *) die "usage: ci-cache.sh plan | restore <base prefix> | build <out dir> | publish <out dir> <prefix> <cold_built_at>" ;;
esac
