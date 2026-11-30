#!/usr/bin/env bash
# Lives in scripts/crabbox/. Runs on the box via `crabbox run --script`.
# Build the web bundle and the `oxy` binary. Run from the repo root on the box.
# Needs setup-box.sh and install-cargo-git.sh done. No credentials.
set -euo pipefail
. "$HOME/.cargo/env"

phase() { echo "==> $1 (elapsed ${SECONDS}s)"; }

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
export CARGO_PROFILE_DEV_DEBUG=0
cargo build -p oxy-server
echo "cargo build took $((SECONDS - start))s"

echo "Total ${SECONDS}s. Binary: $PWD/target/debug/oxy"
