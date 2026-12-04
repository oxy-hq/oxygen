#!/usr/bin/env bash
# Runs on the laptop. Take screenshots, and with --video a recording, of the app running on a box, and
# bring the files back, for the pull request's Demo section (internal-docs/pr-demos.md).
#
#   scripts/crabbox/demo.sh [--video] [--as <persona>] [--no-sync] <slug> <path>...
#
#   scripts/crabbox/demo.sh --video luong-oltp-ui /admin /admin/tenants
#
# The box needs the app up (up.sh, then rebuild-app.sh after an edit). A headless Chromium on the box
# signs in through /dev-login, opens each path and writes one PNG per path, plus flow.webm and flow.gif
# with --video (capture-demo.sh, capture-demo.mjs). `crabbox run --artifact-glob` brings them back as one
# tarball, which is unpacked into .crabbox/demo/<slug>/ (gitignored).
#
# The box needs no desktop lease and gets no credential. This script stops at the files: the laptop,
# where gh is signed in, is what puts them on the pull request.
#
# The capture uses the Chromium the box was leased with (`browser: true` in .crabbox.yaml), so nothing
# is downloaded for it. The first capture on a box still installs ffmpeg, for the GIF (about 30 s);
# later ones take 25 s with --no-sync, 10 s of it the capture, and about 50 s with a sync. A box
# leased without a browser downloads Playwright's Chromium and its system packages first (about 90 s).
set -euo pipefail
video=() persona=staff sync=()
while [ $# -gt 0 ]; do
  case "$1" in
    --video) video=(--video); shift ;;
    --as) persona=${2:?--as needs a persona}; shift 2 ;;
    --no-sync) sync=(--no-sync); shift ;;
    --) shift; break ;;
    -*) echo "unknown option $1" >&2; exit 2 ;;
    *) break ;;
  esac
done
slug=${1:?usage: demo.sh [--video] [--as <persona>] [--no-sync] <slug> <path>...}
shift
[ -n "${AWS_PROFILE:-}" ] || { echo "AWS_PROFILE is not set. Run: export AWS_PROFILE=oxy-playground" >&2; exit 1; }
cd "$(git rev-parse --show-toplevel)"

# The command line the box's shell runs, each argument quoted for it.
remote=$(printf '%q ' scripts/crabbox/capture-demo.sh ${video[@]+"${video[@]}"} --as "$persona" "$@")

log=$(mktemp "${TMPDIR:-/tmp}/crabbox-demo.XXXXXX")
trap 'rm -f "$log"' EXIT
crabbox run --id "$slug" --no-hydrate --record-local ${sync[@]+"${sync[@]}"} \
  --artifact-glob 'artifacts/demo/**' --shell "$remote" 2>&1 | tee "$log"

tarball=$(sed -n 's/^artifact kind=artifact-glob path=\([^ ]*\) .*/\1/p' "$log" | tail -1)
[ -n "$tarball" ] && [ -f "$tarball" ] || { echo "the run brought no files back" >&2; exit 1; }
out=.crabbox/demo/$slug
rm -rf "$out"
mkdir -p "$out"
tar -xzf "$tarball" -C "$out" --strip-components=2
echo
echo "Files, under $PWD:"
find "$out" -type f | sort | sed 's/^/  /'
[ ${#video[@]} -eq 0 ] || [ -f "$out/flow.gif" ] || echo "No flow.gif: convert $out/flow.webm with the ffmpeg line in internal-docs/pr-demos.md."
echo "Put them in the pull request's Demo section: internal-docs/pr-demos.md, \"Embedding them\"."
