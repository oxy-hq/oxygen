#!/usr/bin/env bash
# Lives in scripts/crabbox/. Runs on the box (demo.sh on the laptop calls it). Make sure the box can drive
# a headless Chromium, then run capture-demo.mjs with the arguments given. Output goes to artifacts/demo/.
# Needs the app up (run-app.sh) and `pnpm install` done (build-app.sh). No credentials.
#
# What a standard box lacks, measured 2026-12-04 on Ubuntu 26.04 arm64 (m9gd.2xlarge, Singapore):
#   - a browser: `playwright install chromium` downloads the revision web-app's Playwright pins
#     (25 s, 700 MB under ~/.cache/ms-playwright);
#   - eight shared libraries Chromium links against (libatk, libgbm, libasound, ...) and every font:
#     `playwright install-deps chromium` installs 74 packages (31 s). Without it the browser exits
#     with "libatk-1.0.so.0: cannot open shared object file";
#   - ffmpeg, to turn the recording into a GIF (31 s). The ffmpeg Playwright downloads only writes .webm.
# All three are skipped once done: a second capture spends about a second here.
set -euo pipefail
cd "$(pwd -P)"
export DEBIAN_FRONTEND=noninteractive

(cd web-app && pnpm exec playwright install chromium >/dev/null)

shell=$(find "$HOME/.cache/ms-playwright" -type f -name chrome-headless-shell | head -1)
[ -n "$shell" ] || { echo "playwright install left no chrome-headless-shell under ~/.cache/ms-playwright" >&2; exit 1; }
if ldd "$shell" | grep -q 'not found' || [ "$(fc-list :lang=en family 2>/dev/null | wc -l)" -eq 0 ]; then
  echo "==> installing Chromium's system packages (once per box)"
  out=$(cd web-app && sudo env "PATH=$PATH" pnpm exec playwright install-deps chromium 2>&1) ||
    { tail -n 20 <<<"$out" >&2; exit 1; }
fi
if ! command -v ffmpeg >/dev/null 2>&1; then
  echo "==> installing ffmpeg (once per box)"
  # Best effort: without it the recording stays a .webm, which demo.sh says.
  out=$(sudo apt-get install -y -qq --no-install-recommends ffmpeg 2>&1) ||
    echo "NOTE could not install ffmpeg: $(tail -n 1 <<<"$out")"
fi

rm -rf artifacts/demo
exec node scripts/crabbox/capture-demo.mjs --out artifacts/demo "$@"
