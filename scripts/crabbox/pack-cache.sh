#!/usr/bin/env bash
# Lives in scripts/crabbox/. Runs on the box via `crabbox run --no-sync --script`, as the last step of
# refresh-cache.sh, after build-app.sh and run-app.sh have succeeded. Packs the build outputs and uploads
# them through presigned PUT URLs made on the laptop; the box holds no AWS credential.
# Usage: pack-cache.sh <commit> <rust-key> <private-git-key> <cargo-lock-key> <target-build url> <target-incremental url> <cargo-home url>
#
#   target-build        target/ without target/debug/incremental
#   target-incremental  target/debug/incremental (rustc's per-crate caches, the workspace crates only)
#   cargo-home          ~/.cargo/registry and ~/.cargo/git, so a box downloads no crate and needs no git credential
# A URL may be file://<path> instead: the archive is left there, not uploaded (ci-cache.sh, which
# uploads with its own credential).
# Three archives because they restore in parallel (zstd decompresses on one core per stream) and because
# a presigned PUT takes at most 5 GB.
set -euo pipefail
usage="usage: pack-cache.sh <commit> <rust-key> <private-git-key> <cargo-lock-key> <target-build url> <target-incremental url> <cargo-home url>"
[ "$#" = 7 ] || { echo "$usage" >&2; exit 1; }
commit=$1 rust_key=$2 private_git_key=$3 cargo_lock_key=$4
cd "$(pwd -P)"
[ "$PWD" = /work/oxygen-internal ] || { echo "expected to run in /work/oxygen-internal, got $PWD; run prepare-workdir.sh first" >&2; exit 1; }

echo "==> stop the app"
bash scripts/crabbox/stop-app.sh

echo "==> the build must be settled: one more build has to compile nothing"
out=$(scripts/crabbox/cargo.sh build -p oxy-server 2>&1) || { echo "$out" >&2; exit 1; }
if grep -q '^ *Compiling' <<<"$out"; then
  echo "cargo still had work to do; the cache would not be warm:" >&2
  grep '^ *Compiling' <<<"$out" | head -5 >&2
  exit 1
fi

echo "==> record what the artifacts were built from"
python3 scripts/crabbox/source-mtimes.py record target/.source-mtimes.json
# shellcheck disable=SC1091
. "$HOME/.cargo/env"
cat >target/.crabbox-cache.json <<JSON
{"commit":"$commit","rust_key":"$rust_key","private_git_key":"$private_git_key","cargo_lock_key":"$cargo_lock_key","rustc":"$(rustc --version)","built_at":"$(date -u +%Y-%m-%dT%H:%M:%SZ)"}
JSON
cat target/.crabbox-cache.json

pack_and_upload() { # <name> <url> <tar args...>
  local name=$1 url=$2 file=/tmp/crabbox-cache-$1.tar.zst start=$SECONDS size code
  shift 2
  tar "$@" | zstd -T0 -3 -q -o "$file" -f
  size=$(stat -c %s "$file")
  [ "$size" -lt 5000000000 ] || { echo "$name is $size bytes; a presigned PUT takes at most 5 GB. Split it further." >&2; exit 1; }
  # file://<path>: leave the archive there instead of uploading it. ci-cache.sh packs this way
  # and uploads with the job's own credential, which the build never sees.
  if [ "${url#file://}" != "$url" ]; then
    mv "$file" "${url#file://}"
    echo "$name: $((size / 1048576)) MiB packed to ${url#file://} in $((SECONDS - start))s"
    return
  fi
  code=$(curl -sS -o /dev/null -w '%{http_code}' -T "$file" "$url")
  rm -f "$file"
  [ "$code" = 200 ] || { echo "upload of $name failed with HTTP $code" >&2; exit 1; }
  echo "$name: $((size / 1048576)) MiB packed and uploaded in $((SECONDS - start))s"
}
echo "==> pack and upload"
pack_and_upload target-build "$5" -C "$PWD" --exclude=target/debug/incremental -cf - target
pack_and_upload target-incremental "$6" -C "$PWD" -cf - target/debug/incremental
pack_and_upload cargo-home "$7" -C "$HOME/.cargo" -cf - registry git
