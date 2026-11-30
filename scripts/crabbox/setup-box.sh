#!/usr/bin/env bash
# Lives in scripts/crabbox/. Runs on the box via `crabbox run --script`.
# Idempotent box setup for oxy-hq/oxygen-internal on Ubuntu 24.04/26.04 arm64.
# Run as a non-root user with passwordless sudo. Contains no secrets.
# Versions are the ones the repo pins at origin/main (e4580e0a4, 2026-11-29):
#   rust 1.100.0        <- rust-toolchain.toml
#   node 26             <- .node-version (CI: actions/setup-node node-version: 26)
#   pnpm 11.22.0        <- package.json "packageManager" (via corepack)
#   python 3.14 pinned in .python-version, but scripts only need python3 (CI uses the OS one)
#   mold 2.42.0         <- .github/actions/setup-mold/action.yaml (optional, best effort)
#   postgres:18-alpine  <- crates/core/src/database/docker.rs
set -euo pipefail

RUST_VERSION=1.100.0
NODE_MAJOR=26
PNPM_VERSION=11.22.0
MOLD_VERSION=2.42.0
MOLD_SHA256_AARCH64=3c9a0a3624aac8a2007569ae50c33b3129a0f0ae8bcc974aeee2f8939d295190

# up.sh starts a copy of this script in the background before the tree is synced (prepare-workdir.sh).
# When that copy is running or has succeeded, wait for it instead of doing the work twice.
if [ -z "${CRABBOX_SETUP_IN_BACKGROUND:-}" ] && [ -f /tmp/crabbox-setup.pid ]; then
  waited=0
  while [ ! -f /tmp/crabbox-setup.status ] && kill -0 "$(cat /tmp/crabbox-setup.pid)" 2>/dev/null; do
    sleep 1
    waited=$((waited + 1))
  done
  if [ "$(cat /tmp/crabbox-setup.status 2>/dev/null)" = ok ]; then
    echo "setup-box ran in the background (waited ${waited}s for it): $(tail -n 1 /tmp/crabbox-setup.log)"
    exit 0
  fi
  echo "the background setup-box failed; running it again here. The end of its log:"
  tail -n 20 /tmp/crabbox-setup.log || true
fi

[ "$(uname -m)" = aarch64 ] || { echo "expected aarch64, got $(uname -m)" >&2; exit 1; }
[ "$(id -u)" != 0 ] || { echo "run as a non-root user" >&2; exit 1; }
export DEBIAN_FRONTEND=noninteractive

echo "==> apt packages"
sudo apt-get update -qq
# build-essential/clang/cmake/pkg-config/libssl-dev: C/C++ deps (bundled duckdb, openssl via
#   connectorx/ece, V8 via deno_core). Not listed in CI (runner images carry them); safe superset.
# protobuf-compiler: the only apt package CI installs (lance needs protoc).
# git curl ca-certificates: cargo uses git-fetch-with-cli (.cargo/config.toml).
# python3: scripts/dev-up.sh, scripts/dev-slots.py. jq/unzip/xz-utils: tooling.
sudo apt-get install -y -qq --no-install-recommends \
  build-essential clang lld cmake pkg-config libssl-dev protobuf-compiler \
  git curl wget ca-certificates gnupg python3 jq unzip xz-utils rsync

echo "==> mold $MOLD_VERSION (best effort, same as CI; falls back to the system linker)"
if ! command -v mold >/dev/null || ! mold --version | grep -q "$MOLD_VERSION"; then
  tmp=$(mktemp -d)
  if wget -q --timeout=30 -O "$tmp/mold.tgz" \
      "https://github.com/rui314/mold/releases/download/v$MOLD_VERSION/mold-$MOLD_VERSION-aarch64-linux.tar.gz" &&
     echo "$MOLD_SHA256_AARCH64  $tmp/mold.tgz" | sha256sum -c - >/dev/null; then
    sudo tar -C /usr/local --strip-components=1 --no-overwrite-dir -xzf "$tmp/mold.tgz"
    sudo ln -sf /usr/local/bin/mold /usr/bin/ld   # CI makes mold the default ld this way
  else
    echo "WARN: mold unavailable, building with the default linker"
  fi
  rm -rf "$tmp"
fi

echo "==> rustup + Rust $RUST_VERSION"
if ! command -v rustup >/dev/null && [ ! -x "$HOME/.cargo/bin/rustup" ]; then
  curl -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain "$RUST_VERSION"
fi
# shellcheck disable=SC1091
. "$HOME/.cargo/env"
rustup toolchain install "$RUST_VERSION" --profile minimal -c clippy -c rustfmt
rustup default "$RUST_VERSION"

echo "==> node $NODE_MAJOR (NodeSource) + pnpm $PNPM_VERSION (corepack)"
if ! command -v node >/dev/null || [ "$(node -p 'process.versions.node.split(".")[0]')" != "$NODE_MAJOR" ]; then
  curl -fsSL "https://deb.nodesource.com/setup_${NODE_MAJOR}.x" | sudo -E bash -
  sudo apt-get install -y -qq nodejs
fi
# Node 25+ ships no corepack (Dockerfile.fleet comment), so install it from npm.
command -v corepack >/dev/null || sudo npm install -g corepack@latest
sudo corepack enable
corepack prepare "pnpm@$PNPM_VERSION" --activate

echo "==> just (the repo's command runner)"
if ! command -v just >/dev/null; then
  curl -fsSL https://just.systems/install.sh | sudo bash -s -- --to /usr/local/bin
fi

echo "==> docker (Postgres 18 container; optional Airhouse/ClickHouse)"
if ! command -v docker >/dev/null; then
  curl -fsSL https://get.docker.com | sudo sh
fi
sudo systemctl enable --now docker
id -nG | grep -qw docker || sudo usermod -aG docker "$USER"
# Pulled here so that run-app.sh does not wait for it. Same tag as run-app.sh.
sudo docker pull -q postgres:18-alpine

echo "Versions: $(rustc --version) | node $(node -v) | pnpm $(pnpm --version 2>/dev/null || echo '?')"
