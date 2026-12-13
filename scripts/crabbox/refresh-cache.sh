#!/usr/bin/env bash
# Runs on the laptop. Builds the build cache that up.sh restores on new boxes. Usage: refresh-cache.sh
#
# Leases a box, builds everything on it without the cache (toolchain, private git dependencies, web
# build, cargo build, app start), packs target/ and the cargo registry and git databases, uploads them
# to s3://$CRABBOX_CACHE_BUCKET/oxygen-internal/<id>/ through presigned URLs, points latest.json at
# them (unless another refresh already published a newer commit), stops the box, and deletes all but
# the two newest caches and the one latest.json names, and the archive of the Airhouse images when it is
# missing (images-archive.sh). Takes about 16 minutes. Needs
# AWS_PROFILE=oxy-playground, a clean checkout of origin/main and a `cargo fetch` on the laptop
# (see seed-cargo-git.sh).
#
# WHEN TO RUN IT. The cache is only a starting point; cargo rebuilds whatever differs, so a stale cache
# is slower, never wrong. up.sh prints a NOTE when the cache no longer matches. Rebuild it when:
#   - rust-toolchain.toml changed: the cache is not restored at all and every crate compiles (about 11 min);
#   - Cargo.lock changed a dependency many crates use (arrow, datafusion, tokio, duckdb …);
#   - a private oxy-hq git dependency moved: up.sh has to copy it from the laptop again (about 1 min).
# Whoever sees the NOTE runs this; an agent may. Nothing runs it on a schedule yet.
#
#   CACHE_ANY_REF=1     allow a tree that is not a clean origin/main (for testing this script)
#   CACHE_SLUG=<slug>   use this lease name
set -euo pipefail
[ -n "${AWS_PROFILE:-}" ] || { echo "AWS_PROFILE is not set. Run: export AWS_PROFILE=oxy-playground" >&2; exit 1; }
cd "$(git rev-parse --show-toplevel)"
# shellcheck source=scripts/crabbox/lib.sh
. scripts/crabbox/lib.sh
keep_laptop_awake

commit=$(git rev-parse HEAD)
if [ "${CACHE_ANY_REF:-}" != 1 ]; then
  git fetch --quiet origin main
  [ "$commit" = "$(git rev-parse origin/main)" ] || { echo "HEAD is not origin/main. The cache should be built from main (CACHE_ANY_REF=1 to override)." >&2; exit 1; }
  [ -z "$(git status --porcelain)" ] || { echo "The working tree has changes; they would be built into the cache (CACHE_ANY_REF=1 to override)." >&2; exit 1; }
fi
aws s3api head-bucket --region "$CRABBOX_CACHE_REGION" --bucket "$CRABBOX_CACHE_BUCKET" >/dev/null ||
  { echo "cannot reach s3://$CRABBOX_CACHE_BUCKET with AWS_PROFILE=$AWS_PROFILE" >&2; exit 1; }

short=${commit:0:9}
slug=${CACHE_SLUG:-cache-build-$short}
# Two refreshes of one commit would share this slug, and so one box: up.sh reuses a box its slug
# already has, and the second refresh's commands would run against the first one's build.
if [ -z "${CACHE_SLUG:-}" ] && running_boxes | slug_has_box "$slug"; then
  echo "A box for $slug is already running: another refresh of this commit, or one that failed and left its box." >&2
  echo "Wait for it, or stop it with scripts/crabbox/down.sh $slug. CACHE_SLUG=$slug reuses it on purpose." >&2
  exit 1
fi
# The id starts with a UTC timestamp, so ids sort by age.
prefix=$CRABBOX_CACHE_ROOT/$(date -u +%Y%m%dT%H%M%SZ)-$short
s3=s3://$CRABBOX_CACHE_BUCKET

up_log=$(mktemp "${TMPDIR:-/tmp}/crabbox-refresh.XXXXXX")
CRABBOX_CACHE=none scripts/crabbox/up.sh "$slug" | tee "$up_log"
# up.sh says which slug it leased: a suffixed one when $slug was still held by an earlier lease.
slug=$(sed -n 's/^CRABBOX_SLUG //p' "$up_log" | tail -1)
rm -f "$up_log"
[ -n "$slug" ] || { echo "up.sh did not report the slug it leased" >&2; exit 1; }

urls=()
for archive in $CRABBOX_CACHE_ARCHIVES; do
  urls+=("$(scripts/crabbox/presign.py PUT "$CRABBOX_CACHE_BUCKET" "$prefix/$archive.tar.zst" --expires 1800)")
done
rust=$(rust_key) private_git=$(private_git_key) cargo_lock=$(cargo_lock_key)
# 2>&1: Crabbox prints the command line, upload URLs included, on stderr. They must not reach the terminal.
# --record-local=false: nor the laptop's local run history, which keeps the command line (up.sh says more).
crabbox run --id "$slug" --no-hydrate --no-sync --record-local=false --script scripts/crabbox/pack-cache.sh -- \
  "$commit" "$rust" "$private_git" "$cargo_lock" "${urls[@]}" 2>&1 | grep -v 'X-Amz-Signature'

for archive in $CRABBOX_CACHE_ARCHIVES; do
  aws s3api head-object --region "$CRABBOX_CACHE_REGION" --bucket "$CRABBOX_CACHE_BUCKET" --key "$prefix/$archive.tar.zst" >/dev/null ||
    { echo "$prefix/$archive.tar.zst is not in the bucket; latest.json is unchanged and the box $slug is still running" >&2; exit 1; }
done
# The archive of the Airhouse images (images-archive.sh), when the bucket has none for this tree's references.
# Built on the box, which has Docker; a failure costs only the archive, never the cache.
images_key=$(images_archive_key) || images_key=""
if [ -n "$images_key" ] && ! images_archive_exists "$images_key"; then
  image_url=$(scripts/crabbox/presign.py PUT "$CRABBOX_CACHE_BUCKET" "$images_key" --expires 1800)
  crabbox run --id "$slug" --no-hydrate --no-sync --record-local=false --script scripts/crabbox/images-archive.sh -- put "$image_url" 2>&1 |
    grep -v 'X-Amz-Signature' || echo "NOTE: the Airhouse images archive was not uploaded; boxes pull the images" >&2
fi
# latest.json last: until it is replaced, new boxes keep restoring the previous cache. publish_latest
# (lib.sh) leaves it alone when it already names a newer commit: another refresh finished first.
# This build started from an empty target/, so it starts a new chain (latest_entry in lib.sh).
latest=$(latest_entry "$prefix" "$commit" "$(date -u +%Y-%m-%dT%H:%M:%SZ)")
rc=0
publish_latest "$latest" "$commit" || rc=$?
case $rc in
  0) echo "latest.json -> $prefix" ;;
  2) ;;
  *) echo "could not update latest.json; it is unchanged and the box $slug is still running" >&2; exit 1 ;;
esac

scripts/crabbox/down.sh "$slug"

current=$(prune_old_caches)
[ -z "$images_key" ] || prune_old_images "$(basename "$images_key")" || true
echo "Done. up.sh now restores ${current:-whatever latest.json names}."
