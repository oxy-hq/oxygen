#!/usr/bin/env bash
# Put back the prebuilt V8 static library that rust-cache deletes on save.
#
#   restore-rusty-v8.sh [target-dir]
#
# Why: the `v8` crate's build script downloads `librusty_v8.a` into
# `<OUT_DIR>/../../../gn_out/obj/` and tells rustc to link from there. Under
# cargo 1.100's build-dir layout (`target/<profile>/build/<pkg>/<hash>/out`)
# that is `target/<profile>/build/gn_out/`, a directory rust-cache's save-time
# cleanup does not recognise as a package, so it deletes it. The build script's
# recorded output survives, though, so a restored cache holds a "fresh" v8
# build script that points rustc at a library that is not there.
#
# Nothing notices until the `v8` lib itself has to recompile without its build
# script re-running: any feature change in one of its dependencies does it.
# #4897 did it (temporal_capi -> ... -> stable_deref_trait), and every job then
# failed with "could not find native static library `rusty_v8`".
#
# So: for each v8 build-script output in the restored target dir, if the
# library it points at is missing, fetch the archive the build script recorded
# (`static lib URL: ...`) and lay it out exactly as the build script would:
# the decompressed `.a`, plus the `.sum` file holding the URL. Archives are kept
# in $RUSTY_V8_CI_CACHE (cached by the restore-rusty-v8 action), so this costs no
# github.com release download on a cache hit. Prints `downloaded=true` to
# $GITHUB_OUTPUT when it had to download one.
set -euo pipefail

# The only place the archive may come from. The URL is read out of a restored
# cache entry, so it is data, not configuration: a URL anywhere else (a
# tampered or corrupted entry) is refused rather than downloaded and linked.
allowed_url_prefix='https://github.com/denoland/rusty_v8/releases/download/'

target="${1:-${CARGO_TARGET_DIR:-target}}"
cache_dir="${RUSTY_V8_CI_CACHE:-$HOME/.cache/rusty-v8-ci}"
downloaded=false

if [[ ! -d "$target" ]]; then
  echo "no target dir at $target; nothing to restore"
  exit 0
fi
# Both spellings: cargo records the path as it was given, which may run
# through a symlink (macOS's /tmp is /private/tmp).
target_abs="$(cd "$target" && pwd)"
target_real="$(cd "$target" && pwd -P)"

# The build script's recorded stdout. V1 layout: <profile>/build/v8-<hash>/output;
# cargo 1.100's V2 layout: <profile>/build/v8/<hash>/run/stdout.
# (A while-read loop, not mapfile: build-oxy-cli also runs this on macOS's bash 3.2.)
outputs="$(find "$target" -maxdepth 7 -type f \( -name output -o -name stdout \) -path '*/build/v8*' \
  -exec grep -l '^static lib URL: ' {} + 2>/dev/null || true)"

if [[ -z "$outputs" ]]; then
  echo "no cached v8 build-script output; the build script will fetch the library itself"
  # If this is wrong (cargo moved its layout again), the listing shows where to look.
  find "$target" -maxdepth 5 -path '*/build/v8*' 2>/dev/null | head -n 20 || true
  exit 0
fi

while IFS= read -r output; do
  url="$(sed -n 's/^static lib URL: //p' "$output" | tail -n1)"
  dir="$(sed -n 's/^cargo:\{1,2\}rustc-link-search=\(native=\)\{0,1\}//p' "$output" | grep 'gn_out/obj$' | tail -n1 || true)"
  if [[ -z "$url" || -z "$dir" ]]; then
    echo "::warning title=rusty_v8::$output names no URL or link-search dir; leaving it to cargo"
    continue
  fi
  # `..` too: curl collapses dot segments, so a prefix check alone would let
  # `.../releases/download/../../../other/repo/...` through.
  if [[ "$url" != "$allowed_url_prefix"* || "$url" == *..* ]]; then
    echo "::error title=rusty_v8::$output names $url, not a denoland/rusty_v8 release; refusing to download it"
    exit 1
  fi
  # The link-search dir comes from the same entry and is where this writes.
  case "$dir" in
    "$target_abs"/* | "$target_real"/*) ;;
    *)
      echo "::error title=rusty_v8::$output points rustc at $dir, outside $target_abs; refusing to write there"
      exit 1
      ;;
  esac
  if [[ "$dir" == *..* ]]; then
    echo "::error title=rusty_v8::$output points rustc at $dir; refusing a path with .."
    exit 1
  fi
  lib="$dir/librusty_v8.a"
  sum="$dir/librusty_v8.sum"
  if [[ -f "$lib" && -f "$sum" && "$(cat "$sum")" == "$url" ]]; then
    echo "present: $lib"
    continue
  fi

  mkdir -p "$cache_dir" "$dir"
  archive="$cache_dir/$(printf '%s' "$url" | tr -c 'A-Za-z0-9' '_')"
  if [[ ! -s "$archive" ]]; then
    echo "downloading $url"
    curl --proto '=https' --tlsv1.2 --fail --silent --show-error --location \
      --retry 5 --retry-all-errors --retry-delay 5 \
      --output "$archive.tmp" "$url"
    mv "$archive.tmp" "$archive"
    downloaded=true
  else
    echo "from cache: $archive"
  fi

  if [[ "$url" == *.gz ]]; then
    gzip -dc "$archive" >"$lib.tmp"
  else
    cp "$archive" "$lib.tmp"
  fi
  mv "$lib.tmp" "$lib"
  printf '%s' "$url" >"$sum"
  echo "restored: $lib ($(du -h "$lib" | cut -f1))"
done <<<"$outputs"

if [[ -n "${GITHUB_OUTPUT:-}" ]]; then
  echo "downloaded=$downloaded" >>"$GITHUB_OUTPUT"
fi
