#!/usr/bin/env bash
# Runs on the laptop and touches no bucket and no box: scripts/crabbox/cache-guards.test.sh
#
# Tests the guards that keep two refresh-cache.sh runs from breaking the build cache (lib.sh:
# cache_is_older, publish_latest, cache_ids_to_prune, and refresh-cache.sh calling them), ci-cache.sh's
# choice between a cold and an incremental build, and seed-cargo-git.sh's choice of bare clone. `aws` and `crabbox` are stubs on PATH: the bucket is a
# directory, an ETag is a hash of the file, and put-object honours --if-match and --if-none-match the
# way S3's conditional writes do.
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
work=$(mktemp -d "${TMPDIR:-/tmp}/cache-guards.XXXXXX")
trap 'rm -rf "$work"' EXIT
fails=0
check() { # <name> <expected> <actual>
  if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: expected [$2], got [$3]"; fails=$((fails + 1)); fi
}
# The throwaway repositories below must not run the developer's global git hooks.
export GIT_CONFIG_COUNT=3 GIT_CONFIG_KEY_0=core.hooksPath GIT_CONFIG_VALUE_0=/dev/null \
  GIT_CONFIG_KEY_1=user.name GIT_CONFIG_VALUE_1=test GIT_CONFIG_KEY_2=user.email GIT_CONFIG_VALUE_2=test@example.com

# --- stubs ---------------------------------------------------------------------------------------
mkdir -p "$work/bin" "$work/bucket"
cat >"$work/bin/aws" <<'STUB'
#!/usr/bin/env bash
# The aws calls refresh-cache.sh and lib.sh make, against the directory $STUB_BUCKET (one bucket).
# STUB_RACE=<file>: before the next put-object, move that file over latest.json, as a refresh that
# finishes in between would.
set -euo pipefail
svc=$1 op=$2; shift 2
key="" body="" ifm="" ifnm="" pos=()
while [ "$#" -gt 0 ]; do
  case $1 in
    --key) key=$2; shift 2 ;;
    --body) body=$2; shift 2 ;;
    --if-match) ifm=$2; shift 2 ;;
    --if-none-match) ifnm=$2; shift 2 ;;
    --region|--bucket|--query|--output|--content-type|--filters) shift 2 ;;
    --recursive|--quiet) shift ;;
    *) pos+=("$1"); shift ;;
  esac
done
path() { local p=${1#s3://}; echo "$STUB_BUCKET/${p#*/}"; }  # s3://<bucket>/<key> -> file
etag() { printf '"%s"' "$(shasum -a 256 <"$1" | cut -c1-16)"; }
case $svc.$op in
  ec2.describe-instances) printf '%s' "${STUB_BOXES:-}" ;;
  s3api.head-bucket) ;;
  s3api.head-object) [ -f "$STUB_BUCKET/$key" ] || exit 254; wc -c <"$STUB_BUCKET/$key" | tr -d ' ' ;;
  s3api.get-object)
    f=$STUB_BUCKET/$key
    [ -f "$f" ] || { echo "An error occurred (NoSuchKey) when calling the GetObject operation" >&2; exit 254; }
    cp "$f" "${pos[0]}"; etag "$f"; echo ;;
  s3api.put-object)
    f=$STUB_BUCKET/$key
    mkdir -p "$(dirname "$f")"
    if [ -n "${STUB_RACE:-}" ] && [ -f "$STUB_RACE" ]; then mv "$STUB_RACE" "$f"; fi
    if [ -n "$ifnm" ] && [ -f "$f" ]; then echo "An error occurred (PreconditionFailed)" >&2; exit 254; fi
    if [ -n "$ifm" ] && { [ ! -f "$f" ] || [ "$(etag "$f")" != "$ifm" ]; }; then
      echo "An error occurred (PreconditionFailed)" >&2; exit 254
    fi
    cp "$body" "$f" ;;
  s3.cp) # `aws s3 cp s3://<key> -` (cache_latest), or `aws s3 cp - s3://<key>` (an upload)
    if [ "${pos[0]}" = - ]; then cat >"$(path "${pos[1]}")"; else cat "$(path "${pos[0]}")"; fi ;;
  s3.ls)
    for d in "$(path "${pos[0]}")"*/; do [ -d "$d" ] && echo "                           PRE $(basename "$d")/"; done; true ;;
  s3.rm) rm -rf "$(path "${pos[0]}")" ;;
  *) echo "stub aws: unexpected $svc $op" >&2; exit 2 ;;
esac
STUB
cat >"$work/bin/crabbox" <<'STUB'
#!/usr/bin/env bash
# crabbox cp --id <slug> <tarball> <dest>: log the call and what the tarball holds.
# crabbox run ... pack-cache.sh -- <5 args> <3 upload urls>: "upload" each url (presign stub: put:<key>).
echo "crabbox $*" >>"$STUB_CRABBOX_LOG"
# refresh-cache.sh pipes run's output through grep, which fails on none; the real crabbox always prints.
echo "stub crabbox: $1"
[ "$1" != cp ] || tar -tzf "$4" >>"$STUB_CRABBOX_LOG"
for a in "$@"; do
  case $a in put:*) f=$STUB_BUCKET/${a#put:}; mkdir -p "$(dirname "$f")"; echo archive >"$f" ;; esac
done
STUB
chmod +x "$work/bin/aws" "$work/bin/crabbox"
export PATH=$work/bin:$PATH STUB_BUCKET=$work/bucket STUB_CRABBOX_LOG=$work/crabbox.log

# --- a repository with history: c1 <- c2 <- c3, and c9 on an unrelated branch ----------------------
repo=$work/repo
git init -q -b main "$repo"
cd "$repo"
git commit -q --allow-empty -m c1; c1=$(git rev-parse HEAD)
git commit -q --allow-empty -m c2; c2=$(git rev-parse HEAD)
git commit -q --allow-empty -m c3; c3=$(git rev-parse HEAD)
git switch -q --orphan other
git commit -q --allow-empty -m c9; c9=$(git rev-parse HEAD)
git switch -q main
# shellcheck source=scripts/crabbox/lib.sh
. "$here/lib.sh"
CRABBOX_CACHE_BUCKET=test-bucket
latest=$STUB_BUCKET/$CRABBOX_CACHE_ROOT/latest.json
entry() { printf '{"prefix":"%s/%s","commit":"%s"}' "$CRABBOX_CACHE_ROOT" "$1" "$2"; }
publish() { local rc=0; publish_latest "$(entry "$1" "$2")" "$2" >/dev/null || rc=$?; echo "$rc"; }

# --- cache_is_older --------------------------------------------------------------------------------
older() { if cache_is_older "$1" "$2"; then echo yes; else echo no; fi; }
check "an ancestor is older" yes "$(older "$c1" "$c3")"
check "a descendant is not older" no "$(older "$c3" "$c1")"
check "the same commit is not older" no "$(older "$c2" "$c2")"
check "an unrelated commit is not older" no "$(older "$c9" "$c3")"
check "no current commit is not older" no "$(older "$c1" "")"
check "an unknown commit is not older" no "$(older "$c1" 0123456789abcdef0123456789abcdef01234567)"

# --- publish_latest --------------------------------------------------------------------------------
check "first publish creates latest.json" 0 "$(publish id-c2 "$c2")"
check "  it names c2" "$c2" "$(json_field "$(cat "$latest")" commit)"
check "a newer commit replaces it" 0 "$(publish id-c3 "$c3")"
check "an older commit leaves it (returns 2)" 2 "$(publish id-c1 "$c1")"
check "  it still names c3" "$c3" "$(json_field "$(cat "$latest")" commit)"
check "the same commit may replace it" 0 "$(publish id-c3b "$c3")"
check "  it names the new prefix" "$CRABBOX_CACHE_ROOT/id-c3b" "$(json_field "$(cat "$latest")" prefix)"
# A refresh of c3 writes latest.json between this refresh's read and its write: the conditional put
# fails, the read is repeated, and the c2 refresh then sees c3 and stands down.
entry id-c2 "$c2" >"$latest"
entry id-c3 "$c3" >"$work/race.json"
check "c2 racing a c3 publish stands down" 2 "$(STUB_RACE=$work/race.json publish id-c2b "$c2")"
check "  latest.json names c3" "$c3" "$(json_field "$(cat "$latest")" commit)"
# The other way round: c3 racing a c2 publish reads again and still publishes.
entry id-c1 "$c1" >"$latest"
entry id-c2 "$c2" >"$work/race.json"
check "c3 racing a c2 publish still publishes" 0 "$(STUB_RACE=$work/race.json publish id-c3 "$c3")"
check "  latest.json names c3" "$c3" "$(json_field "$(cat "$latest")" commit)"

# --- cache_ids_to_prune ----------------------------------------------------------------------------
ids=$'20261201T0300Z-a\n20261202T0900Z-d\n20261201T0900Z-b\n20261202T0100Z-c'
prune() { printf '%s\n' "$ids" | cache_ids_to_prune "$1" | tr '\n' ' '; }
check "keeps the two newest" "20261201T0300Z-a 20261201T0900Z-b " "$(prune 20261202T0900Z-d)"
check "never deletes the one latest.json names" "20261201T0900Z-b " "$(prune 20261201T0300Z-a)"
check "two caches: deletes nothing" "" "$(printf 'x\ny\n' | cache_ids_to_prune y | tr '\n' ' ')"

# --- refresh-cache.sh end to end: an older refresh finishes after two newer ones -------------------
# A copy of the repository's crabbox scripts in a throwaway checkout at c1, with up.sh, down.sh and
# presign.py replaced by stubs. latest.json names a c3 cache that is the OLDEST by name; two newer
# caches exist. The old script pointed latest.json at its own c1 cache and then deleted the c3 one.
rc_repo=$work/refresh
git clone -q "$repo" "$rc_repo"
cd "$rc_repo"
git checkout -q "$c1"
mkdir -p scripts/crabbox
cp "$here/refresh-cache.sh" "$here/lib.sh" scripts/crabbox/
# refresh-cache.sh reads the slug it leased from up.sh's CRABBOX_SLUG line (#4852), as the real up.sh prints it.
printf '#!/bin/sh\necho "$@" >>"$STUB_CRABBOX_LOG"\nfor a; do last=$a; done\necho "CRABBOX_SLUG $last"\n' >scripts/crabbox/up.sh
printf '#!/bin/sh\necho down "$@" >>"$STUB_CRABBOX_LOG"\n' >scripts/crabbox/down.sh
printf '#!/bin/sh\necho "put:$3"\n' >scripts/crabbox/presign.py
chmod +x scripts/crabbox/*
printf '[toolchain]\nchannel = "1.0.0"\n' >rust-toolchain.toml
: >Cargo.lock
rm -rf "${STUB_BUCKET:?}/$CRABBOX_CACHE_ROOT"
for id in 20261130T0000Z-c3 20261201T0000Z-x 20261201T0100Z-y; do
  mkdir -p "$STUB_BUCKET/$CRABBOX_CACHE_ROOT/$id"
  echo archive >"$STUB_BUCKET/$CRABBOX_CACHE_ROOT/$id/target-build.tar.zst"
done
entry 20261130T0000Z-c3 "$c3" >"$latest"
rc=0
out=$(CRABBOX_CACHE_BUCKET=test-bucket CACHE_ANY_REF=1 AWS_PROFILE=stub bash scripts/crabbox/refresh-cache.sh 2>&1) || rc=$?
[ "$rc" = 0 ] || sed 's/^/    | /' <<<"$out"
check "an older refresh exits 0" 0 "$rc"
check "  and leaves latest.json on c3" "$c3" "$(json_field "$(cat "$latest")" commit)"
check "  and keeps the c3 cache latest.json names" yes "$([ -d "$STUB_BUCKET/$CRABBOX_CACHE_ROOT/20261130T0000Z-c3" ] && echo yes || echo no)"
caches() { local d; for d in "$STUB_BUCKET/$CRABBOX_CACHE_ROOT"/*/; do basename "$d"; done | tr '\n' ' ' | sed 's/ $//'; }
mine=$(cd "$STUB_BUCKET/$CRABBOX_CACHE_ROOT" && for d in *-"${c1:0:9}"; do echo "$d"; done)
check "  and deletes the caches that are neither newest nor named" "20261130T0000Z-c3 20261201T0100Z-y $mine" "$(caches)"
check "  and stops its box" 1 "$(grep -c "^down cache-build-${c1:0:9}$" "$STUB_CRABBOX_LOG")"
# A refresh of this same commit while its box runs: refused, nothing leased.
: >"$STUB_CRABBOX_LOG"
rc=0
out=$(STUB_BOXES="cache-build-${c1:0:9}	m9gd.2xlarge	2026-12-02T00:00:00Z" CRABBOX_CACHE_BUCKET=test-bucket CACHE_ANY_REF=1 \
  AWS_PROFILE=stub bash scripts/crabbox/refresh-cache.sh 2>&1) || rc=$?
check "a second refresh of one commit is refused" 1 "$rc"
check "  and leases nothing" 0 "$(grep -c "cache-build" "$STUB_CRABBOX_LOG" || true)"

# --- ci-cache.sh plan: cold or incremental ----------------------------------------------------------
cp "$here/ci-cache.sh" scripts/crabbox/
plan() { # <latest.json content or empty> [env...]: prints mode and base_prefix
  if [ -n "$1" ]; then printf '%s\n' "$1" >"$latest"; else rm -f "$latest"; fi
  shift
  env "$@" CRABBOX_CACHE_BUCKET=test-bucket bash scripts/crabbox/ci-cache.sh plan 2>/dev/null |
    sed -n -E 's/^(mode|base_prefix)=//p' | tr '\n' ' ' | sed 's/ *$//'
}
fresh=$(date -u +%Y-%m-%dT%H:%M:%SZ)
cached() { printf '{"prefix":"%s/old","commit":"%s","rust_key":"%s","cold_built_at":"%s"}' "$CRABBOX_CACHE_ROOT" "$c1" "$1" "$2"; }
check "plan: no cache yet is cold" "cold" "$(plan "")"
check "plan: a recent chain is incremental on it" "incremental $CRABBOX_CACHE_ROOT/old" "$(plan "$(cached 1.0.0 "$fresh")")"
check "plan: another Rust is cold" "cold" "$(plan "$(cached 0.9.0 "$fresh")")"
check "plan: a chain without cold_built_at is cold" "cold" "$(plan "$(cached 1.0.0 "")")"
check "plan: a chain 8 days old is cold" "cold" "$(plan "$(cached 1.0.0 2020-01-01T00:00:00Z)")"
check "plan: CACHE_COLD=true is cold" "cold" "$(plan "$(cached 1.0.0 "$fresh")" CACHE_COLD=true)"
check "plan: CACHE_COLD=false stays incremental" "incremental $CRABBOX_CACHE_ROOT/old" "$(plan "$(cached 1.0.0 "$fresh")" CACHE_COLD=false)"
check "plan: incremental carries cold_built_at forward" "$fresh" \
  "$(printf '%s\n' "$(cached 1.0.0 "$fresh")" >"$latest"; CRABBOX_CACHE_BUCKET=test-bucket bash scripts/crabbox/ci-cache.sh plan 2>/dev/null | sed -n 's/^cold_built_at=//p')"
# The previous cache's target-build archive decides too: at COLD_ABOVE_BYTES the next cache starts cold,
# before pack-cache.sh's 5 GB refusal leaves main without a new cache.
old_build=$STUB_BUCKET/$CRABBOX_CACHE_ROOT/old/target-build.tar.zst
mkdir -p "$(dirname "$old_build")" && printf '0123456789' >"$old_build"
check "plan: a previous target-build archive under the size line stays incremental" "incremental $CRABBOX_CACHE_ROOT/old" \
  "$(plan "$(cached 1.0.0 "$fresh")" CACHE_COLD_ABOVE_BYTES=11)"
check "plan: a previous target-build archive at the size line is cold" "cold" \
  "$(plan "$(cached 1.0.0 "$fresh")" CACHE_COLD_ABOVE_BYTES=10)"
rm -rf "$(dirname "$old_build")"
cd "$repo"

# --- prune-units.py: only older units of a package the build still uses are deleted ----------------
pt=$work/prune/debug
unit() { mkdir -p "$pt/build/$1/$2/out" && printf x >"$pt/build/$1/$2/out/file"; }
units() { (cd "$pt/build" && find . -mindepth 2 -maxdepth 2 -type d | sed 's#^\./##' | sort | tr '\n' ' ' | sed 's/ $//'); }
unit foo aaaaaaaaaaaaaaaa; unit foo bbbbbbbbbbbbbbbb; unit bar cccccccccccccccc; unit bar dddddddddddddddd
unit unused eeeeeeeeeeeeeeee; unit gn_out not-a-hash
{
  printf '{"reason":"compiler-artifact","filenames":["%s/build/foo/bbbbbbbbbbbbbbbb/out/libfoo.rlib"]}\n' "$pt"
  printf '{"reason":"build-script-executed","out_dir":"%s/build/bar/cccccccccccccccc/out"}\n' "$pt"
  echo 'a line that is not JSON'
} >"$work/prune/build.json"
python3 "$here/prune-units.py" "$pt" "$work/prune/build.json" --dry-run >/dev/null
check "prune-units: --dry-run deletes nothing" \
  "bar/cccccccccccccccc bar/dddddddddddddddd foo/aaaaaaaaaaaaaaaa foo/bbbbbbbbbbbbbbbb gn_out/not-a-hash unused/eeeeeeeeeeeeeeee" "$(units)"
out=$(python3 "$here/prune-units.py" "$pt" "$work/prune/build.json")
check "prune-units: older units of packages the build uses go; other directories stay" \
  "bar/cccccccccccccccc foo/bbbbbbbbbbbbbbbb gn_out/not-a-hash unused/eeeeeeeeeeeeeeee" "$(units)"
check "  and it says how many" 1 "$(grep -c 'deleted 2 older units' <<<"$out")"
unit foo aaaaaaaaaaaaaaaa
printf '{"reason":"compiler-artifact","filenames":["%s/build/foo/ffffffffffffffff/out/libfoo.rlib"]}\n' "$pt" >>"$work/prune/build.json"
out=$(python3 "$here/prune-units.py" "$pt" "$work/prune/build.json")
check "prune-units: a unit the build names that is not on disk stops it deleting anything" \
  "bar/cccccccccccccccc foo/aaaaaaaaaaaaaaaa foo/bbbbbbbbbbbbbbbb gn_out/not-a-hash unused/eeeeeeeeeeeeeeee" "$(units)"
check "  and it says why" 1 "$(grep -c 'not on disk' <<<"$out")"
# The package cargo was asked to build: its artifact is named where cargo hard-links it, in target/debug.
rm -rf "$pt" && unit srv 1111111111111111 && unit srv 2222222222222222 && unit srv 3333333333333333
printf bin >"$pt/build/srv/2222222222222222/out/oxy" && ln "$pt/build/srv/2222222222222222/out/oxy" "$pt/oxy"
printf '{"reason":"compiler-artifact","package_id":"path+file:///w/crates/server#srv@0.1.0","filenames":["%s/oxy"]}\n' "$pt" >"$work/prune/build.json"
printf '{"reason":"build-script-executed","package_id":"path+file:///w/crates/server#srv@0.1.0","out_dir":"%s/build/srv/3333333333333333/out"}\n' "$pt" >>"$work/prune/build.json"
python3 "$here/prune-units.py" "$pt" "$work/prune/build.json" >/dev/null
check "prune-units: the unit holding a hard-linked artifact is kept" "srv/2222222222222222 srv/3333333333333333" "$(units)"
unit srv 1111111111111111 && rm "$pt/oxy" && cp "$pt/build/srv/2222222222222222/out/oxy" "$pt/oxy"
out=$(python3 "$here/prune-units.py" "$pt" "$work/prune/build.json")
check "prune-units: an artifact that is a copy, in no unit, leaves its whole package alone" \
  "srv/1111111111111111 srv/2222222222222222 srv/3333333333333333" "$(units)"
check "  and it says so" 1 "$(grep -c 'left untouched' <<<"$out")"

# --- seed-cargo-git.sh: the revision is only in the second bare clone ------------------------------
home=$work/cargo-home
for n in 1111 2222; do git init -q --bare "$home/git/db/airlayer-$n"; done
src=$work/src
git init -q -b main "$src"
git -C "$src" commit -q --allow-empty -m dep
rev=$(git -C "$src" rev-parse HEAD)
git -C "$src" push -q "$home/git/db/airlayer-2222" main
proj=$work/proj
git init -q -b main "$proj"
printf 'source = "git+https://github.com/oxy-hq/airlayer?rev=%s#%s"\n' "$rev" "$rev" >"$proj/Cargo.lock"
seed() { (cd "$proj" && CARGO_HOME=$home bash "$here/seed-cargo-git.sh" test-slug 2>&1); }
: >"$STUB_CRABBOX_LOG"
rc=0; out=$(seed) || rc=$?
check "seed-cargo-git finds the revision in the second clone" 0 "$rc"
check "  and copies that clone, not the first" "airlayer-2222" \
  "$(sed -n 's#^git/db/\(airlayer-[0-9]*\)/$#\1#p' "$STUB_CRABBOX_LOG" | sort -u | tr '\n' ' ' | sed 's/ $//')"
check "  and sends it to the box" 1 "$(grep -c 'crabbox cp --id test-slug' "$STUB_CRABBOX_LOG")"
missing=deadbeefdeadbeefdeadbeefdeadbeefdeadbeef  # in neither clone, whatever $rev is
printf 'source = "git+https://github.com/oxy-hq/airlayer?rev=%s#%s"\n' "$missing" "$missing" >"$proj/Cargo.lock"
rc=0; out=$(seed) || rc=$?
check "a revision in no clone is refused" 1 "$rc"
check "  and says so" 1 "$(grep -c 'in none of the 2 bare clones' <<<"$out")"

# --- source-mtimes.py: recipes started together in one directory all record the manifest -----------
# With one shared temporary name, 7 of 40 such runs failed (2026-12-04).
mt=$work/mtimes
mkdir -p "$mt/src" "$mt/target"
for i in $(seq 1 400); do echo "$i" >"$mt/src/f$i"; done
rc=0
for _ in 1 2 3; do
  pids=()
  for _ in 1 2 3 4 5 6 7 8; do
    (cd "$mt" && python3 "$here/source-mtimes.py" record target/.source-mtimes.json >/dev/null 2>&1) &
    pids+=($!)
  done
  for pid in "${pids[@]}"; do wait "$pid" || rc=1; done
done
check "source-mtimes: eight records at once in one directory all succeed" 0 "$rc"
check "  and leave a manifest that parses and no temporary file" "401 0" \
  "$(python3 -c 'import json,sys; print(sum(1 for k in json.load(open(sys.argv[1])) if k.startswith("src")))' "$mt/target/.source-mtimes.json") $(find "$mt/target" -name '*.tmp' | wc -l | tr -d ' ')"

echo
if [ "$fails" = 0 ]; then echo "all passed"; else echo "$fails failed"; exit 1; fi
