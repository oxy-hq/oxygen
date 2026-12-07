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
#   nextest 0.9.148     <- .github/workflows/ci.yaml env NEXTEST_VERSION (the just test recipes need it)
#   postgres:18-alpine  <- crates/commands/src/docker.rs
set -euo pipefail

RUST_VERSION=1.100.0
NODE_MAJOR=26
PNPM_VERSION=11.22.0
MOLD_VERSION=2.42.0
NEXTEST_VERSION=0.9.148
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
# needrestart only lists, never restarts. Its default on this image restarts every service that uses a
# library apt just upgraded. On 2026-12-03 this script's own apt upgraded libssl while the build cache
# restore (prepare-workdir.sh's crabbox-restore unit) was downloading: needrestart restarted that unit,
# which began extracting again over the half-done target/, and systemd-resolved with it, so the second
# run's downloads failed with "Could not resolve host". It ended rc=1 on a box with 20G of target/.
sudo mkdir -p /etc/needrestart/conf.d
echo "\$nrconf{restart} = 'l';" | sudo tee /etc/needrestart/conf.d/90-crabbox.conf >/dev/null

# apt with time limits. On 2026-12-02 the region's mirror sent one package at about 150 KB/s and
# apt-get took 17 minutes; per-connection timeouts do not catch a slow transfer, only a silent one. So
# the download runs on its own (--download-only) under a wall-clock limit, and on failure once more
# against the main archive instead of the EC2 regional one. A second failure stops this script. The
# install itself then runs from the local cache, without a limit, so dpkg is never killed mid-unpack.
APT_OPTS=(-o Acquire::http::Timeout=30 -o Acquire::https::Timeout=30 -o Acquire::Retries=2)
apt_fetch() {
  sudo timeout 180 apt-get "${APT_OPTS[@]}" update -qq &&
    sudo timeout 300 apt-get "${APT_OPTS[@]}" install -y -qq --no-install-recommends --download-only "$@"
}
apt_install_or_fail() {
  if ! apt_fetch "$@"; then
    echo "WARN: apt download failed or took over 5 minutes; retrying against the main Ubuntu archive"
    # <region>.ec2.archive.ubuntu.com -> archive.ubuntu.com, and the same for ports.ubuntu.com.
    for f in /etc/apt/sources.list.d/ubuntu.sources /etc/apt/sources.list; do
      [ ! -f "$f" ] || sudo sed -i -E 's#://[a-z0-9-]+\.ec2\.(archive|ports)\.ubuntu\.com#://\1.ubuntu.com#g' "$f"
    done
    apt_fetch "$@" || { echo "ERROR: downloading $* failed against both mirrors" >&2; exit 1; }
  fi
  sudo apt-get "${APT_OPTS[@]}" install -y -qq --no-install-recommends "$@"
}

echo "==> apt packages"
# build-essential/clang/cmake/pkg-config/libssl-dev: C/C++ deps (bundled duckdb, openssl via
#   connectorx/ece, V8 via deno_core). Not listed in CI (runner images carry them); safe superset.
# protobuf-compiler: the only apt package CI installs (lance needs protoc).
# git curl ca-certificates: cargo uses git-fetch-with-cli (.cargo/config.toml).
# python3: scripts/dev-up.sh, scripts/dev-slots.py. jq/unzip/xz-utils: tooling.
apt_install_or_fail \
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

echo "==> cargo-nextest $NEXTEST_VERSION"
if ! cargo nextest --version 2>/dev/null | grep -q "nextest $NEXTEST_VERSION"; then
  curl -fsSL --retry 2 "https://get.nexte.st/$NEXTEST_VERSION/linux-arm" | tar -xzf - -C "$HOME/.cargo/bin"
fi

echo "==> node $NODE_MAJOR (NodeSource) + pnpm $PNPM_VERSION (corepack)"
if ! command -v node >/dev/null || [ "$(node -p 'process.versions.node.split(".")[0]')" != "$NODE_MAJOR" ]; then
  curl -fsSL "https://deb.nodesource.com/setup_${NODE_MAJOR}.x" | sudo -E bash -
  apt_install_or_fail nodejs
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
# CRABBOX_SETUP_NO_DOCKER=1: ci-cache.sh runs this script inside a container, to build the cache
# the way a box does; it runs no app, and a container has no systemd.
if [ "${CRABBOX_SETUP_NO_DOCKER:-}" = 1 ]; then
  echo "skipped (CRABBOX_SETUP_NO_DOCKER=1)"
else
  if ! command -v docker >/dev/null; then
    curl -fsSL https://get.docker.com | sudo sh
  fi
  sudo systemctl enable --now docker
  id -nG | grep -qw docker || sudo usermod -aG docker "$USER"
  # Pulled here so that run-app.sh does not wait for it. Same tag as run-app.sh.
  sudo docker pull -q postgres:18-alpine
fi

# The agent is optional: any failure in here prints a warning and never stops the box setup. Each step
# ends in `|| return 1` because set -e does not apply inside a function that is the condition of an if.
install_box_agent() {
  local src=$1 dst=/usr/local/lib/crabbox/box-agent.py unit=/etc/systemd/system/crabbox-box-agent.service
  local unit_tmp changed=0
  unit_tmp=$(mktemp) || return 1
  # IPAddressDeny/Allow: only the tailnet and loopback may connect; the script checks the peer again.
  cat >"$unit_tmp" <<'UNIT' || return 1
[Unit]
Description=Crabbox box process agent (read-only /proc snapshot on port 9910)
After=network.target

[Service]
ExecStart=/usr/bin/python3 /usr/local/lib/crabbox/box-agent.py
DynamicUser=yes
ProtectSystem=strict
ProtectHome=yes
NoNewPrivileges=yes
PrivateTmp=yes
IPAddressDeny=any
IPAddressAllow=100.64.0.0/10 127.0.0.0/8
Restart=always
RestartSec=2

[Install]
WantedBy=multi-user.target
UNIT
  if ! cmp -s "$src" "$dst"; then
    sudo install -D -m 0644 "$src" "$dst" || return 1
    changed=1
  fi
  if ! cmp -s "$unit_tmp" "$unit"; then
    sudo install -m 0644 "$unit_tmp" "$unit" || return 1
    sudo systemctl daemon-reload || return 1
    changed=1
  fi
  rm -f "$unit_tmp"
  sudo systemctl enable --now crabbox-box-agent.service || return 1
  if [ "$changed" = 1 ]; then sudo systemctl restart crabbox-box-agent.service || return 1; fi
}

echo "==> process agent (crabbox-box-agent.service, port 9910; see README, Live process agent)"
# The script comes from the tree when this runs from it, else from /tmp/crabbox-box-agent.py, which up.sh
# uploads beside this script (the tree is not on the box yet when the background copy runs).
# No systemd (the container ci-cache.sh uses): skipped.
agent_src=""
for f in "$(dirname "${BASH_SOURCE[0]}")/box-agent.py" /tmp/crabbox-box-agent.py; do
  if [ -f "$f" ]; then agent_src=$f; break; fi
done
if [ ! -d /run/systemd/system ] || [ "${CRABBOX_SETUP_NO_DOCKER:-}" = 1 ]; then
  echo "skipped (no systemd, or CRABBOX_SETUP_NO_DOCKER=1)"
elif [ -z "$agent_src" ]; then
  echo "WARN: box-agent.py not found next to this script or in /tmp; the box has no process agent"
elif ! install_box_agent "$agent_src"; then
  echo "WARN: process agent not installed: a step failed (see its output above)"
fi

echo "Versions: $(rustc --version) | node $(node -v) | pnpm $(pnpm --version 2>/dev/null || echo '?')"
