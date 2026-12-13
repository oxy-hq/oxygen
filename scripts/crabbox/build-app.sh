#!/usr/bin/env bash
# Lives in scripts/crabbox/. Runs on the box via `crabbox run --script`.
# Build the web bundle and the `oxy` binary. Run from the repo root on the box.
# Needs setup-box.sh and install-cargo-git.sh done. No credentials.
set -euo pipefail
# The lease directory is a symlink to the fixed build path (prepare-workdir.sh); work at the real path.
cd "$(pwd -P)"
# shellcheck disable=SC1091
. "$HOME/.cargo/env"

phase() { echo "==> $1 (elapsed ${SECONDS}s)"; }

# Only with OXY_BOX_AIRHOUSE=1: pull the Postgres and Airhouse images in the background while this builds;
# run-app.sh waits for them. Never fails the build (prefetch-images.sh).
if [ "${OXY_BOX_AIRHOUSE:-0}" = 1 ]; then scripts/crabbox/prefetch-images.sh start || true; fi

# crates/server/dist is a symlink to web-app/dist, embedded by include_dir! at compile time,
# so the web build must precede cargo build.
export NODE_OPTIONS=--max-old-space-size=8192
start=$SECONDS
phase "pnpm install"
pnpm install --frozen-lockfile
echo "pnpm install took $((SECONDS - start))s"

start=$SECONDS
phase "web build (vite build, same as .github/workflows/ci.yaml)"
pnpm --filter oxy-web exec vite build
echo "web build took $((SECONDS - start))s"

start=$SECONDS
phase "cargo build -p oxy-server"
# cargo.sh restores source mtimes first. It must run after the web build: vite rewrites web-app/dist,
# which crates/server embeds, and an unchanged bundle gets its recorded mtimes back there.
scripts/crabbox/cargo.sh build -p oxy-server
echo "cargo build took $((SECONDS - start))s"

echo "Total ${SECONDS}s. Binary: $PWD/target/debug/oxy"
