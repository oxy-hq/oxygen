#!/usr/bin/env bash
# Runs on the laptop or a box and touches no bucket, registry or Docker: scripts/crabbox/images-archive.test.sh
#
# Tests the archive of the Airhouse images (prefetch-images.sh, "THE ARCHIVE"): the key and what changes it, that
# the archive can never displace a build cache or be deleted by the cache prune, the three-URL argument list of
# prepare-workdir.sh (four with --airhouse), what `prefetch-images.sh start` does for a good, absent, corrupt or
# unloadable archive, and that after a load every reference the Rust constants name is in the store, the
# digest-only MinIO one included. `aws`, `presign.py`, `docker`, `ctr`, `zstd` and `sudo` are stubs on PATH.
# Run it with the shebang's bash (macOS /bin/bash is 3.2).
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
repo_root=$(cd "$here/../.." && pwd -P)
work=$(mktemp -d "${TMPDIR:-/tmp}/images-archive.XXXXXX")
trap 'rm -rf "$work"' EXIT
fails=0
check() { # <name> <expected> <actual>
  if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: expected [$2], got [$3]"; fails=$((fails + 1)); fi
}

# --- a checkout with the real scripts and the real files the image names are read from ---------------
proj=$work/proj
d=crates/composition/commands/src/docker
mkdir -p "$proj/scripts/crabbox" "$proj/$d"
cp "$here/prefetch-images.sh" "$here/lib.sh" "$here/images-archive.sh" "$proj/scripts/crabbox/"
cp "$repo_root/$d/airhouse.rs" "$proj/$d/"
cp "$repo_root/crates/composition/commands/src/docker.rs" "$proj/crates/composition/commands/src/docker.rs"
cd "$proj"
pf=scripts/crabbox/prefetch-images.sh

# --- the key: one reader for the references and the key ------------------------------------------------
names=$(bash $pf names)
check "names: three references" 3 "$(printf '%s\n' "$names" | wc -l | tr -d ' ')"
check "names: MinIO is pinned by digest" 1 "$(printf '%s\n' "$names" | grep -c 'minio:.*@sha256:')"
key=$(bash $pf key)
check "key: twelve hex digits" 1 "$(printf '%s' "$key" | grep -c -E '^[0-9a-f]{12}$')"
check "key: stable" "$key" "$(bash $pf key)"
expected=$({ printf '%s\n' "$names"; echo arm64; } | { sha256sum 2>/dev/null || shasum -a 256; } | cut -c1-12)
check "key: the hash of the names this reader prints, and arm64" "$expected" "$key"
# Change each reference in the source the names are read from: the key must follow it.
airhouse=$d/airhouse.rs dockerrs=crates/composition/commands/src/docker.rs
changed() { # <file> <sed expression>: the key after that edit, the file restored
  cp "$1" "$work/orig"
  sed -i.bak "$2" "$1" && rm -f "$1.bak"
  bash $pf key
  cp "$work/orig" "$1"
}
check "key: a new Airhouse tag changes it" different "$([ "$(changed $airhouse 's/^\(const AIRHOUSE_IMAGE_TAG: &str = "\)[^"]*/\10.0.1/')" != "$key" ] && echo different || echo same)"
check "key: a new Airhouse repository changes it" different "$([ "$(changed $airhouse 's#^\(const AIRHOUSE_IMAGE_REPO: &str = "\)[^"]*#\1ghcr.io/other/airhouse#')" != "$key" ] && echo different || echo same)"
check "key: a new MinIO digest changes it" different "$([ "$(changed $airhouse 's/^\(const MINIO_IMAGE: .*@sha256:\)./\1x/')" != "$key" ] && echo different || echo same)"
check "key: a new Postgres tag changes it" different "$([ "$(changed $dockerrs 's/^\(const POSTGRES_IMAGE: &str = "\)[^"]*/\1postgres:19-alpine/')" != "$key" ] && echo different || echo same)"
check "key: AIRHOUSE_IMAGE_TAG in the environment changes it, as it changes the pull" different \
  "$([ "$(AIRHOUSE_IMAGE_TAG=9.9.9 bash $pf key)" != "$key" ] && echo different || echo same)"
check "key: back to the first value once the files are restored" "$key" "$(bash $pf key)"

# --- the archive is a plain object: the cache prune never sees it, and it never displaces a cache -----
bucket=$work/bucket
mkdir -p "$work/bin" "$bucket/oxygen-internal"
cat >"$work/bin/aws" <<'STUB'
#!/usr/bin/env bash
# Just what lib.sh calls here, against the directory $STUB_BUCKET. `s3 ls` prints what the real one prints:
# PRE lines for directories, then date, time, size and name for plain objects.
svc=$1 op=$2; shift 2
echo "aws $svc $op $*" >>"$STUB_AWS_LOG"
key="" pos=()
while [ "$#" -gt 0 ]; do
  case $1 in
    --key) key=$2; shift 2 ;;
    --region|--bucket|--query|--output) shift 2 ;;
    --recursive|--quiet) shift ;;
    *) pos+=("$1"); shift ;;
  esac
done
path() { local p=${1#s3://}; echo "$STUB_BUCKET/${p#*/}"; }
case $svc.$op in
  s3api.head-object) [ -f "$STUB_BUCKET/$key" ] || exit 254 ;;
  s3.cp) cat "$(path "${pos[0]}")" ;;
  s3.ls)
    for d in "$(path "${pos[0]}")"*/; do [ -d "$d" ] && echo "                           PRE $(basename "$d")/"; done
    for f in "$(path "${pos[0]}")"*; do [ -f "$f" ] && echo "$(date -u -r "$f" '+%Y-%m-%d %H:%M:%S') $(wc -c <"$f" | tr -d ' ') $(basename "$f")"; done
    true ;;
  s3.rm) rm -rf "$(path "${pos[0]}")" ;;
  *) echo "stub aws: unexpected $svc $op" >&2; exit 2 ;;
esac
STUB
chmod +x "$work/bin/aws"
export PATH=$work/bin:$PATH STUB_BUCKET=$bucket STUB_AWS_LOG=$work/aws.log
: >"$STUB_AWS_LOG"
# shellcheck source=scripts/crabbox/lib.sh
. scripts/crabbox/lib.sh
CRABBOX_CACHE_BUCKET=test-bucket
root=$bucket/$CRABBOX_CACHE_ROOT
for id in 20261201T0000Z-a 20261202T0000Z-b 20261203T0000Z-c 20261204T0000Z-d; do
  mkdir -p "$root/$id" && echo archive >"$root/$id/target-build.tar.zst"
done
printf '{"prefix":"%s/20261204T0000Z-d","commit":"x"}' "$CRABBOX_CACHE_ROOT" >"$root/latest.json"
# Five archives, oldest first, the oldest being the one this tree's key names.
n=0
for k in "${key}" aaaaaaaaaaaa bbbbbbbbbbbb cccccccccccc dddddddddddd; do
  n=$((n + 1))
  echo "image $k" >"$root/images-$k.tar.zst"
  touch -t "202612100${n}00" "$root/images-$k.tar.zst"
done
listing() { aws s3 ls "s3://$CRABBOX_CACHE_BUCKET/$CRABBOX_CACHE_ROOT/"; }
present() { (cd "$root" && ls -d -- */ images-* latest.json 2>/dev/null | tr '\n' ' ' | sed 's/ $//'); }
check "the listing holds caches, latest.json and archives" "4 1 5" \
  "$(listing | grep -c PRE) $(listing | grep -c latest.json) $(listing | grep -c 'images-.*tar.zst')"
check "the cache prune never names an archive" "20261201T0000Z-a 20261202T0000Z-b" \
  "$(listing | sed -n 's#^ *PRE \(.*\)/$#\1#p' | cache_ids_to_prune 20261204T0000Z-d | tr '\n' ' ' | sed 's/ $//')"
prune_old_caches >/dev/null 2>&1
check "prune_old_caches deletes only caches: the two newest and the current stay" "20261203T0000Z-c/ 20261204T0000Z-d/" \
  "$(cd "$root" && ls -d -- */ | tr '\n' ' ' | sed 's/ $//')"
check "  and every archive stays" 5 "$(ls "$root" | grep -c '^images-')"
check "  and so does latest.json" yes "$([ -f "$root/latest.json" ] && echo yes || echo no)"
# The archives, newest three and the current one.
check "images_names_to_prune: not the three newest, not the current one however old" \
  "yes" "$([ "$(listing | images_names_to_prune "images-$key.tar.zst" | wc -l | tr -d ' ')" = 1 ] && echo yes || echo no)"
check "  it names the second oldest, not the current one" "images-aaaaaaaaaaaa.tar.zst" \
  "$(listing | images_names_to_prune "images-$key.tar.zst")"
check "  with the current one among the newest it names the two oldest" 2 \
  "$(listing | images_names_to_prune images-dddddddddddd.tar.zst | wc -l | tr -d ' ')"
prune_old_images "images-$key.tar.zst" 2>/dev/null
check "prune_old_images keeps the three newest and the current key" \
  "$(printf '%s\n' "images-$key.tar.zst" images-bbbbbbbbbbbb.tar.zst images-cccccccccccc.tar.zst images-dddddddddddd.tar.zst | sort | tr '\n' ' ')" \
  "$(ls "$root" | grep '^images-' | sort | tr '\n' ' ')"
check "  and the caches and latest.json are untouched" "20261203T0000Z-c/ 20261204T0000Z-d/ latest.json" \
  "$(cd "$root" && ls -d -- */ latest.json | tr '\n' ' ' | sed 's/ $//')"

# --- the argument list up.sh gives prepare-workdir.sh -------------------------------------------------
printf '#!/bin/sh\necho "https://signed.example/$3?X-Amz-Signature=x"\n' >scripts/crabbox/presign.py
chmod +x scripts/crabbox/presign.py
urls() { prepare_urls "$@" 2>/dev/null | tr '\n' ' ' | sed 's/ $//'; }
count() { printf '%s\n' "$1" | tr ' ' '\n' | grep -c '^https://' || true; }
: >"$STUB_AWS_LOG"
plain=$(OXY_BOX_AIRHOUSE=0 urls oxygen-internal/20261204T0000Z-d)
check "without --airhouse: three URLs" 3 "$(count "$plain")"
check "  and no --images" 0 "$(printf '%s' "$plain" | grep -c -e --images || true)"
check "  and no S3 call at all" 0 "$(wc -l <"$STUB_AWS_LOG" | tr -d ' ')"
with=$(OXY_BOX_AIRHOUSE=1 urls oxygen-internal/20261204T0000Z-d)
check "with --airhouse and the archive in the bucket: four URLs" 4 "$(count "$with")"
check "  the first three are the same as without it" "$plain" "$(printf '%s' "$with" | sed 's/ --images .*$//')"
check "  the fourth follows --images and names images-<key>" 1 "$(printf '%s' "$with" | grep -c -e "--images https://signed.example/oxygen-internal/images-$key.tar.zst")"
rm -f "$root/images-$key.tar.zst"
absent=$(OXY_BOX_AIRHOUSE=1 urls oxygen-internal/20261204T0000Z-d)
check "with --airhouse and no archive: the three URLs, no --images" "3 0" "$(count "$absent") $(printf '%s' "$absent" | grep -c -e --images || true)"
echo "image $key" >"$root/images-$key.tar.zst"
cp scripts/crabbox/presign.py "$work/presign.ok"
printf '#!/bin/sh\ncase "$3" in *images-*) exit 1 ;; esac\necho "https://signed.example/$3"\n' >scripts/crabbox/presign.py
unsignable=$(OXY_BOX_AIRHOUSE=1 urls oxygen-internal/20261204T0000Z-d)
check "with --airhouse and the archive URL cannot be signed: the three URLs, never a bare --images" "3 0" "$(count "$unsignable") $(printf '%s' "$unsignable" | grep -c -e --images || true)"
cp "$work/presign.ok" scripts/crabbox/presign.py
check "with --airhouse and no build cache: only the archive" "1" "$(count "$(OXY_BOX_AIRHOUSE=1 urls "")")"
check "with CRABBOX_CACHE=none (refresh-cache.sh): nothing for the images" "0" "$(count "$(CRABBOX_CACHE=none OXY_BOX_AIRHOUSE=1 urls "")")"
# up.sh: the URLs come from prepare_urls and travel in the one unrecorded run.
prepare_run=$(grep -n 'step prepare-workdir crabbox run' "$here/up.sh" | head -1)
check "up.sh: the run that carries the URLs is unrecorded" 1 "$(printf '%s' "$prepare_run" | grep -c -e '--record-local=false')"
check "up.sh: the URLs are on that run alone" 1 "$(grep 'crabbox run' "$here/up.sh" | grep -c '\${urls\[@\]')"
check "up.sh: asks prepare_urls for them" 1 "$(grep -c 'done < <(.*prepare_urls "' "$here/up.sh")"

# --- prefetch-images.sh start, with docker, ctr, zstd and sudo stubbed ---------------------------------
st=$work/state
cat >"$work/bin/sudo" <<'STUB'
#!/usr/bin/env bash
exec "$@"
STUB
cat >"$work/bin/zstd" <<'STUB'
#!/usr/bin/env bash
# zstd -dc <file>: the archive's content; an archive that starts with CORRUPT does not decompress.
[ "$1" = -dc ] || exit 2
head -1 "$2" | grep -q '^CORRUPT' && { echo "zstd: unknown header" >&2; exit 1; }
cat "$2"
STUB
cat >"$work/bin/docker" <<'STUB'
#!/usr/bin/env bash
# What Docker's containerd image store does: a reference with a digest is found by that digest, whatever tag it
# carries, and a loaded image that had no name is only moby-dangling@<digest>.
norm() { sed 's/:[^:/@]*@/@/'; }
case $1.$2 in
  image.inspect) printf '%s\n' "$3" | norm | grep -q -x -F -f <(norm <"$STUB_STATE/have") ;;
  load.*)
    cat >"$STUB_STATE/loading"
    [ -z "${STUB_LOAD_FAIL:-}" ] || { echo "docker: load failed" >&2; exit 1; }
    while read -r kind ref; do
      case $kind in tag) echo "$ref" >>"$STUB_STATE/have" ;; dangling) echo "$ref" >>"$STUB_STATE/dangling" ;; esac
    done <"$STUB_STATE/loading"
    echo "docker load" >>"$STUB_STATE/calls" ;;
  pull.*) echo "${3#-q }${4:-}" >>"$STUB_STATE/pulls"; for a in "$@"; do ref=$a; done; echo "$ref" >>"$STUB_STATE/have" ;;
  *) echo "stub docker: unexpected $*" >&2; exit 2 ;;
esac
STUB
cat >"$work/bin/ctr" <<'STUB'
#!/usr/bin/env bash
# ctr -n moby images tag --force <source> <target>
[ -z "${STUB_CTR_FAIL:-}" ] || exit 1
grep -q -x -F "$6" "$STUB_STATE/dangling" 2>/dev/null || exit 1
echo "$7" >>"$STUB_STATE/have"
echo "ctr tag $7" >>"$STUB_STATE/calls"
STUB
chmod +x "$work/bin/"*

# What `docker save` of the three references holds: a name for each tagged one, and none for the digest-only one.
archive_content() {
  local ref
  for ref in $names; do
    case $ref in *@sha256:*) echo "dangling moby-dangling@${ref##*@}" ;; *) echo "tag $ref" ;; esac
  done
}
# prepare: <archive text or "-" for none> <status or "-" for none>
prepare() {
  [ "$1" = - ] || printf '%s\n' "$1" >"$work/arch"
  [ "$2" = - ] || echo "$2" >"$work/status"
  [ "$2" = - ] || echo done >"$work/pid"
}
run_with() { # <archive text or -> <status or -> [env...]: run the case, print the prefetch log
  local arch=$1 status=$2
  shift 2
  rm -rf "$st" .oxy-dev && mkdir -p "$st" && : >"$st/have" && : >"$st/pulls" && : >"$st/calls"
  rm -f "$work/arch" "$work/status" "$work/pid"
  prepare "$arch" "$status"
  env "$@" STUB_STATE=$st IMAGES_ARCHIVE=$work/arch IMAGES_STATUS=$work/status IMAGES_PID=$work/pid bash $pf start >/dev/null
  env STUB_STATE=$st bash $pf wait 30
}
all_present() { # every reference the Rust constants name is in the store under that exact reference
  local ref ok=yes
  for ref in $names; do STUB_STATE=$st docker image inspect "$ref" || ok="no ($ref)"; done
  echo "$ok"
}
pulled() { sed 's/^.*\/\([^/]*\)$/\1/' "$st/pulls" | cut -d: -f1 | tr '\n' ' ' | sed 's/ $//'; }

out=$(run_with "$(archive_content)" ok)
check "archive present and good: the log says it loaded" 1 "$(grep -c 'loaded from the archive: yes; pulled 0 of 3' <<<"$out")"
check "  and no pull happened" "" "$(cat "$st/pulls")"
check "  and docker load ran once" 1 "$(grep -c '^docker load$' "$st/calls")"
check "  and every reference the Rust constants name is in the store, the digest-only one too" yes "$(all_present)"
check "  and the digest-only reference was named again with ctr" 1 "$(grep -c "^ctr tag ghcr.io/oxy-hq/minio@sha256:" "$st/calls")"
check "  and the archive is deleted after the load" no "$([ -e "$work/arch" ] && echo yes || echo no)"

out=$(run_with - -)
check "no archive attempt (no --airhouse download): every image is pulled, as before" 3 "$(wc -l <"$st/pulls" | tr -d ' ')"
check "  and the log is the old line" 1 "$(grep -c '^prefetch: pulled in ' <<<"$out")"

out=$(run_with - failed)
check "download failed: all three pulled" 3 "$(wc -l <"$st/pulls" | tr -d ' ')"
check "  and the log says there was no archive" 1 "$(grep -c 'no archive of the images' <<<"$out")"
check "  and the references are in the store" yes "$(all_present)"

out=$(run_with "CORRUPT bytes" ok)
check "archive corrupt: all three pulled" 3 "$(wc -l <"$st/pulls" | tr -d ' ')"
check "  and the log says the load failed" 1 "$(grep -c 'loading the archive failed' <<<"$out")"
check "  and the references are in the store" yes "$(all_present)"

out=$(run_with "$(archive_content)" ok STUB_LOAD_FAIL=1)
check "docker load fails: all three pulled" 3 "$(wc -l <"$st/pulls" | tr -d ' ')"
check "  and the references are in the store" yes "$(all_present)"

out=$(run_with "$(archive_content)" ok STUB_CTR_FAIL=1)
check "the digest-only image cannot be named: only it is pulled" minio "$(pulled)"
check "  and the log says loaded, pulled 1 of 3" 1 "$(grep -c 'loaded from the archive: yes; pulled 1 of 3' <<<"$out")"
check "  and the references are in the store" yes "$(all_present)"

out=$(run_with "$(archive_content | grep -v airhouse)" ok)
check "an archive that lacks one image: only that one is pulled" airhouse "$(pulled)"

# --- the loader against a mutation: without naming the digest-only image it is pulled ---------------------
sed 's/have "\$img" || name_digest_image "\$img" || true/have "$img" || true/' scripts/crabbox/prefetch-images.sh >"$work/mutant.sh"
check "the mutant (no ctr tag) really differs" 1 "$(cmp -s "$work/mutant.sh" scripts/crabbox/prefetch-images.sh && echo 0 || echo 1)"
cp scripts/crabbox/prefetch-images.sh "$work/real.sh"
cp "$work/mutant.sh" scripts/crabbox/prefetch-images.sh
out=$(run_with "$(archive_content)" ok)
check "without naming the digest-only image after a load, it is pulled (the test sees it)" minio "$(pulled)"
cp "$work/real.sh" scripts/crabbox/prefetch-images.sh

echo
if [ "$fails" = 0 ]; then echo "all passed"; else echo "$fails failed"; exit 1; fi
