#!/usr/bin/env bash
# Lives in scripts/crabbox/. Runs on the box. Pull the images `oxy start --db-only` needs (Postgres, the
# Airhouse and its MinIO) in the background, so the pull overlaps the build instead of adding to it.
#
#   prefetch-images.sh start        begin pulling (returns at once; build-app.sh calls it first)
#   prefetch-images.sh wait [secs]  wait for that pull, at most <secs> (default 240); run-app.sh calls it
#
# The image names are READ from crates/composition/commands/src/docker/airhouse.rs and docker.rs, the code that
# starts the containers, so they cannot drift from it (an AIRHOUSE_IMAGE_TAG in the environment wins, as
# it does there). The pull is only a head start: a failed or slow one never fails anything, because
# `oxy start` pulls again anyway. The images are public on ghcr.io: no registry login. No credentials.
#
#   prefetch-images.sh names        print the three references, one per line (laptop or box; run from the repo root)
#   prefetch-images.sh key          print the short key of those references (names the S3 archive images-<key>.tar.zst)
#
# THE ARCHIVE (README, "What a box shows"). With `up.sh --airhouse`, prepare-workdir.sh downloads
# s3://.../oxygen-internal/images-<key>.tar.zst (the three images as `docker save | zstd`, written by CI on main
# and refresh-cache.sh) to $IMAGES_ARCHIVE and writes ok or failed to $IMAGES_STATUS. `start` loads it, then pulls
# whatever is still missing, so a missing, partial or corrupt archive, or a failed load, costs only what a pull
# costs. It is insurance against a slow registry day (379 to 802 s on 2026-12-11), not a speed-up. A box without
# `--airhouse` never has the archive and behaves as before.
set -uo pipefail
cd "$(pwd -P)"
pidfile=.oxy-dev/prefetch.pid
log=.oxy-dev/logs/prefetch.log
IMAGES_ARCHIVE=${IMAGES_ARCHIVE:-/work/.images-parts/images.tar.zst}
IMAGES_STATUS=${IMAGES_STATUS:-/tmp/crabbox-images.status}
IMAGES_PID=${IMAGES_PID:-/tmp/crabbox-images.pid}

images() {
  local f=crates/composition/commands/src/docker/airhouse.rs tag repo minio pg
  tag=${AIRHOUSE_IMAGE_TAG:-$(sed -n 's/^const AIRHOUSE_IMAGE_TAG: &str = "\(.*\)";/\1/p' "$f")}
  repo=$(sed -n 's/^const AIRHOUSE_IMAGE_REPO: &str = "\(.*\)";/\1/p' "$f")
  minio=$(sed -n 's/^const MINIO_IMAGE: &str = "\(.*\)";/\1/p' "$f")
  pg=$(sed -n 's/^const POSTGRES_IMAGE: &str = "\(.*\)";/\1/p' crates/composition/commands/src/docker.rs)
  [ -n "$tag" ] && [ -n "$repo" ] && [ -n "$minio" ] && [ -n "$pg" ] || return 1
  printf '%s\n' "$repo:$tag" "$minio" "$pg"
}

# digest_names <image>: a reference with a digest (repo:tag@sha256:...) is stored by Docker under repo@sha256:...
# (the tag is dropped, also on a pull). `docker save` and `docker load` do not keep a name for it: the loaded image
# is only moby-dangling@sha256:... in containerd's store (Docker 29 on these boxes: `docker info` says
# driver-type io.containerd.snapshotter.v1), and `docker create <the reference>` then finds nothing and pulls. Giving
# the loaded image its name back is one `ctr images tag`. Measured on a box 2026-12-13, registries pointed at 127.0.0.1
# in /etc/hosts: without it `docker image inspect` of MinIO failed, with it both forms worked and `docker create` ran.
name_digest_image() {
  local img=$1 digest repo
  case $img in *@sha256:*) ;; *) return 0 ;; esac
  digest=${img##*@}
  repo=${img%@*}
  case ${repo##*/} in *:*) repo=${repo%:*} ;; esac
  sudo ctr -n moby images tag --force "moby-dangling@$digest" "$repo@$digest" >/dev/null 2>&1 || return 1
}

# have <image>: is it in Docker's store under that exact reference?
have() { sudo docker image inspect "$1" >/dev/null 2>&1; }

# load_archive: load the downloaded archive, and name the digest-only references. Prints what it did.
load_archive() {
  local waited=0 pid img
  pid=$(cat "$IMAGES_PID" 2>/dev/null || true)
  # The download starts in prepare-workdir.sh, minutes before the build; this only waits if it is still going.
  while [ -n "$pid" ] && [ "$pid" != done ] && kill -0 "$pid" 2>/dev/null && [ "$waited" -lt 180 ]; do
    sleep 1
    waited=$((waited + 1))
  done
  if [ "$(cat "$IMAGES_STATUS" 2>/dev/null)" != ok ] || [ ! -s "$IMAGES_ARCHIVE" ]; then
    echo "prefetch: no archive of the images on this box ($(cat "$IMAGES_STATUS" 2>/dev/null || echo 'not downloaded')); pulling"
    return 1
  fi
  if ! zstd -dc "$IMAGES_ARCHIVE" | sudo docker load >/dev/null 2>&1; then
    echo "prefetch: loading the archive failed; pulling what is missing"
    rm -f "$IMAGES_ARCHIVE"
    return 1
  fi
  rm -f "$IMAGES_ARCHIVE"
  for img in $imgs; do
    have "$img" || name_digest_image "$img" || true
  done
}

case "${1:-}" in
  names) images ;;
  key)
    # Twelve hex digits of the references and the platform: the S3 archive is images-<key>.tar.zst, so a
    # changed reference is a different object, never a stale one.
    { images && echo arm64; } | { sha256sum 2>/dev/null || shasum -a 256; } | cut -c1-12
    ;;
  start)
    imgs=$(images) || { echo "prefetch: cannot read the image names; skipping (oxy start will pull)"; exit 0; }
    mkdir -p .oxy-dev/logs
    (
      start=$SECONDS
      loaded=0
      attempted=0
      if [ -e "$IMAGES_PID" ] || [ -e "$IMAGES_STATUS" ]; then
        attempted=1
        load_archive && loaded=1
      fi
      pulled=0
      for img in $imgs; do
        # Without an archive attempt every image is pulled, as it always was. After one, only what is missing.
        if [ "$attempted" = 1 ] && have "$img"; then continue; fi
        pulled=$((pulled + 1))
        sudo docker pull -q "$img" >/dev/null 2>&1 &
      done
      wait
      if [ "$attempted" = 1 ]; then
        echo "prefetch: loaded from the archive: $([ "$loaded" = 1 ] && echo yes || echo no); pulled $pulled of 3; $((SECONDS - start))s"
      else
        echo "prefetch: pulled in $((SECONDS - start))s"
      fi
    ) >"$log" 2>&1 &
    echo $! >"$pidfile"
    echo "prefetch: pulling in the background (pid $(cat "$pidfile"))"
    ;;
  wait)
    secs=${2:-240}
    pid=$(cat "$pidfile" 2>/dev/null || true)
    [ -n "$pid" ] || exit 0
    for _ in $(seq 1 "$secs"); do
      kill -0 "$pid" 2>/dev/null || break
      sleep 1
    done
    if kill -0 "$pid" 2>/dev/null; then
      echo "prefetch: still pulling after ${secs}s; going on (oxy start will finish the pull)"
    else
      cat "$log" 2>/dev/null || true
    fi
    ;;
  *) echo "usage: prefetch-images.sh names | key | start | wait [secs]" >&2; exit 2 ;;
esac
exit 0
