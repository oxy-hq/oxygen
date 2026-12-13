#!/usr/bin/env bash
# Lives in scripts/crabbox/. Builds the archive of the three Airhouse images that `up.sh --airhouse` boxes load
# instead of pulling (prefetch-images.sh, "THE ARCHIVE"): s3://$CRABBOX_CACHE_BUCKET/oxygen-internal/images-<key>.tar.zst,
# a plain object directly under the cache root (never a directory: prune_old_caches in lib.sh keeps the two newest
# directories by name, and one called images/ would push a real cache out; a plain object it skips, as it does
# latest.json). <key> is `prefetch-images.sh key`, a hash of the three references, so a changed reference is a
# different object and nothing stale is ever loaded. Run from the repo root.
#
#   images-archive.sh ensure          CI, on main, with the cache role: when the object for this tree's key is absent,
#                                     build it and upload it; then delete all but the three newest and the current key
#   images-archive.sh build <file>    pull the three images (linux/arm64) and write `docker save | zstd` to <file>
#   images-archive.sh put <url>       on a box (refresh-cache.sh): build, then upload to a presigned PUT URL
#
# Who writes it: CI on main (.github/workflows/crabbox-cache.yaml, job `images`) and refresh-cache.sh. Never a box
# started by up.sh: it would let any branch's box write what every later box loads. Loading needs Docker's containerd
# image store (Docker 29's default on a box, `docker info`: driver-type io.containerd.snapshotter.v1): only there does
# `docker save` keep the digest MinIO is pinned by, which prefetch-images.sh then names again. `ensure` switches a
# runner to that store when it is on the classic one.
set -euo pipefail
cd "$(git rev-parse --show-toplevel 2>/dev/null || pwd -P)"
die() { echo "images-archive: $*" >&2; exit 1; }

docker() { if [ -n "${DOCKER_SUDO:-}" ]; then sudo docker "$@"; else command docker "$@"; fi; }
if ! command docker info >/dev/null 2>&1; then DOCKER_SUDO=1; fi

# containerd_store: is Docker on the containerd image store?
containerd_store() { docker info 2>/dev/null | grep -q 'driver-type: io.containerd.snapshotter.v1'; }

use_containerd_store() {
  containerd_store && return 0
  echo "images-archive: switching Docker to the containerd image store"
  sudo mkdir -p /etc/docker
  echo '{"features":{"containerd-snapshotter":true}}' | sudo tee /etc/docker/daemon.json >/dev/null
  sudo systemctl restart docker
  containerd_store || die "Docker is not on the containerd image store (driver-type io.containerd.snapshotter.v1), so a save would not keep MinIO's digest"
}

build() {
  local out=${1:?usage: images-archive.sh build <file>} names img start=$SECONDS
  names=$(scripts/crabbox/prefetch-images.sh names) || die "cannot read the image names"
  [ "$(printf '%s\n' "$names" | wc -l | tr -d ' ')" = 3 ] || die "expected three image references, got: $names"
  containerd_store || die "Docker is not on the containerd image store"
  for img in $names; do
    docker pull -q --platform linux/arm64 "$img" >/dev/null || die "cannot pull $img"
  done
  # shellcheck disable=SC2086  # one reference per word
  docker save $names | zstd -T0 -q -f -o "$out"
  [ -s "$out" ] || die "$out is empty"
  zstd -t -q "$out" || die "$out does not decompress"
  echo "images-archive: $(du -h "$out" | cut -f1) for $(printf '%s ' $names), $((SECONDS - start))s"
}

cmd=${1:-}
[ "$#" -eq 0 ] || shift
case $cmd in
  build) build "$@" ;;
  put)
    url=${1:?usage: images-archive.sh put <url>}
    out=$(mktemp "${TMPDIR:-/tmp}/images-archive.XXXXXX")
    trap 'rm -f "$out"' EXIT
    build "$out"
    code=$(curl -sS -o /dev/null -w '%{http_code}' -T "$out" "$url")
    [ "$code" = 200 ] || die "the upload answered HTTP $code"
    echo "images-archive: uploaded"
    ;;
  ensure)
    # shellcheck source=scripts/crabbox/lib.sh
    . scripts/crabbox/lib.sh
    key=$(images_archive_key)
    if images_archive_exists "$key"; then
      echo "images-archive: $key is already in the bucket"
    else
      use_containerd_store
      out=$(mktemp "${TMPDIR:-/tmp}/images-archive.XXXXXX")
      trap 'rm -f "$out"' EXIT
      build "$out"
      aws s3 cp --region "$CRABBOX_CACHE_REGION" --only-show-errors "$out" "s3://$CRABBOX_CACHE_BUCKET/$key"
      images_archive_exists "$key" || die "$key is not in the bucket after its upload"
      echo "images-archive: uploaded $key"
    fi
    prune_old_images "$(basename "$key")"
    ;;
  *) die "usage: images-archive.sh ensure | build <file> | put <url>" ;;
esac
