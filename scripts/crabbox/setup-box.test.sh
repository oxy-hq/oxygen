#!/usr/bin/env bash
# Runs on the laptop and touches no box: scripts/crabbox/setup-box.test.sh
#
# Runs the whole of setup-box.sh with every system command stubbed, and tests its Node step: a failed
# NodeSource install is retried and then fails the script, dangling corepack shims are removed, and a
# re-run skips only a box that really has node and pnpm.
#
# PATH holds three directories and nothing else, so no node or pnpm of the machine running this can answer:
# $stubs (the commands setup-box.sh calls), the box's shim directory (CRABBOX_SETUP_SHIM_DIR, where
# corepack, pnpm and npm's links live) and $tools (links to the few real tools the script and stubs use).
set -euo pipefail
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
work=$(mktemp -d "${TMPDIR:-/tmp}/setup-box.XXXXXX")
trap 'rm -rf "$work"' EXIT
fails=0
check() { # <name> <expected> <actual>
  if [ "$2" = "$3" ]; then echo "ok   $1"; else echo "FAIL $1: expected [$2], got [$3]"; fails=$((fails + 1)); fi
}

stubs=$work/stubs tools=$work/tools
mkdir -p "$stubs" "$tools"
for t in bash cat rm ln mkdir chmod awk sed grep head tail dirname mktemp touch; do
  ln -s "$(command -v "$t")" "$tools/$t"
done
stub() { # <name> < body
  { echo "#!$tools/bash"; cat; } >"$stubs/$1"
  chmod +x "$stubs/$1"
}

stub uname <<<'echo aarch64'
stub id <<<'echo 1000'
# shellcheck disable=SC2016  # expanded by the stub
stub sleep <<<'echo "$1" >>"$S/sleeps"'
stub timeout <<<'shift; exec "$@"'
stub sudo <<'STUB'
[ "$1" != -E ] || shift
case $1 in
  mkdir | sed) ;;
  tee) cat >/dev/null ;;
  *) exec "$@" ;;
esac
STUB
# The NodeSource setup script, as curl hands it to `sudo -E bash -`. As the real one does, it exits 0 when
# its own apt-get fails: `if ! apt install ...; then handle_error "$?"` reads the status of the `!`.
# STUB_NODESOURCE_FAILS=<n>: its first n runs fail.
stub curl <<'STUB'
case "$*" in
  *deb.nodesource.com*)
    cat <<'SETUP'
n=$(($(cat "$S/nodesource_runs" 2>/dev/null || echo 0) + 1))
echo "$n" >"$S/nodesource_runs"
if [ "$n" -le "${STUB_NODESOURCE_FAILS:-0}" ]; then
  echo "Error: Failed to install packages (Exit Code: 0)"
  exit 0
fi
echo 26.1.0-1nodesource1 >"$S/candidate"
SETUP
    ;;
  *) echo "stub curl: unexpected $*" >&2; exit 2 ;;
esac
STUB
stub apt-cache <<'STUB'
printf 'nodejs:\n  Installed: (none)\n  Candidate: %s\n' "$(cat "$S/candidate" 2>/dev/null || echo 22.22.1+dfsg-1ubuntu1)"
STUB
# Installing nodejs gives the box the candidate's major version (STUB_INSTALL_MAJOR overrides it). As
# on a box, upgrading away from the distro package leaves the shims `corepack enable` made dangling.
stub apt-get <<'STUB'
case " $* " in
  *" --download-only "*) ;;
  *" install "*" nodejs "*)
    echo "install nodejs" >>"$S/apt"
    major=$(cat "$S/candidate" 2>/dev/null || echo 22)
    major=${STUB_INSTALL_MAJOR:-${major%%.*}}
    if [ "$major" != "$(cat "$S/node_major" 2>/dev/null)" ]; then
      for n in corepack pnpm pnpx yarn yarnpkg; do
        if [ -e "$B/$n" ]; then ln -sf "$S/gone/$n.js" "$B/$n"; fi
      done
    fi
    echo "$major" >"$S/node_major"
    ;;
esac
STUB
stub node <<'STUB'
[ -f "$S/node_major" ] || exit 127
case $1 in
  -p) cat "$S/node_major" ;;
  -v) echo "v$(cat "$S/node_major").0.0" ;;
esac
STUB
# `npm install -g corepack` refuses (EEXIST) to write over a link it does not own, dangling or not.
stub npm <<'STUB'
for n in corepack pnpm pnpx yarn yarnpkg; do
  if [ -L "$B/$n" ] || [ -e "$B/$n" ]; then
    echo "npm error code EEXIST: $B/$n" >&2
    exit 1
  fi
done
cp_stub=$S/corepack
cat "$cp_stub" >"$B/corepack"
chmod +x "$B/corepack"
STUB
stub rustc <<<'echo "rustc 1.100.0"'
stub rustup <<<'exit 0'
stub cargo <<<'echo "cargo-nextest 0.9.148"'
stub mold <<<'echo "mold 2.42.0"'
stub just <<<'exit 0'

# What `corepack enable` leaves in the shim directory. STUB_PNPM_BROKEN=1: a pnpm that is not there.
corepack_body() {
  cat <<STUB
#!$tools/bash
STUB
  cat <<'STUB'
[ "$1" = enable ] || exit 0
for n in pnpm pnpx yarn yarnpkg; do
  rm -f "$B/$n"
  if [ "${STUB_PNPM_BROKEN:-}" = 1 ]; then
    ln -s "$S/gone/$n.js" "$B/$n"
  else
    printf '#!%s\necho 11.22.0\n' "$BASH" >"$B/$n"
    chmod +x "$B/$n"
  fi
done
STUB
}

scenario() { # <name>: a fresh box with no node
  S=$work/$1 B=$work/$1/bin
  mkdir -p "$B" "$S/home/.cargo"
  : >"$S/home/.cargo/env"
  corepack_body >"$S/corepack"
}
install_corepack() { cat "$S/corepack" >"$B/corepack" && chmod +x "$B/corepack"; }
# The box of 2026-12-11: the distro's Node 22 and corepack, and shims that point nowhere.
half_installed() {
  echo 22 >"$S/node_major"
  install_corepack
  for n in pnpm pnpx; do ln -s "$S/gone/$n.js" "$B/$n"; done
}
healthy() {
  echo 26 >"$S/node_major"
  install_corepack
  (export S B PATH="$B:$tools" && "$B/corepack" enable)
}
setup() { # [VAR=value ...]: prints the exit code; output goes to $S/out
  local rc=0
  env -i PATH="$stubs:$B:$tools" HOME="$S/home" USER=crabbox TMPDIR="$work" S="$S" B="$B" \
    CRABBOX_SETUP_SHIM_DIR="$B" CRABBOX_SETUP_STATE="$S/crabbox-setup" CRABBOX_SETUP_NO_DOCKER=1 \
    "$@" "$BASH" "$here/setup-box.sh" >"$S/out" 2>&1 || rc=$?
  echo "$rc"
}
background() { setup CRABBOX_SETUP_IN_BACKGROUND=1 "$@"; }
count() { cat "$S/$1" 2>/dev/null || echo 0; }
lines() { if [ -f "$2" ]; then grep -c -- "$1" "$2" || true; else echo 0; fi; } # <pattern> <file>
dangling() { local n found=""; for n in corepack pnpm pnpx yarn yarnpkg; do
  if [ -L "$B/$n" ] && [ ! -e "$B/$n" ]; then found="$found$n "; fi
done; echo "$found"; }

scenario fresh
check "fresh box: succeeds" 0 "$(background)"
check "fresh box: ends on the versions" "Versions: rustc 1.100.0 | node v26.0.0 | pnpm 11.22.0" "$(tail -n 1 "$S/out")"

scenario mirror_down
check "NodeSource fails every time: the script fails" 1 "$(background STUB_NODESOURCE_FAILS=99)"
check "NodeSource fails every time: three attempts" 3 "$(count nodesource_runs)"
check "NodeSource fails every time: the distro's Node is never installed" 0 "$(lines nodejs "$S/apt")"
check "NodeSource fails every time: one line says why" \
  "ERROR: Node step: could not install Node 26 from NodeSource in 3 attempts" "$(grep '^ERROR:' "$S/out")"
check "NodeSource fails every time: no Versions line" 0 "$(lines '^Versions:' "$S/out")"

scenario one_503
check "NodeSource fails once: succeeds" 0 "$(background STUB_NODESOURCE_FAILS=1)"
check "NodeSource fails once: two attempts" 2 "$(count nodesource_runs)"
check "NodeSource fails once: backs off before the second" 15 "$(head -n 1 "$S/sleeps" 2>/dev/null)"

scenario half
half_installed
check "half-installed box: succeeds in one pass" 0 "$(background)"
check "half-installed box: no dangling shim left" "" "$(dangling)"
check "half-installed box: ends on Node 26 and pnpm" \
  "Versions: rustc 1.100.0 | node v26.0.0 | pnpm 11.22.0" "$(tail -n 1 "$S/out")"

scenario live_links
healthy
cat "$B/corepack" >"$S/corepack.js" && chmod +x "$S/corepack.js"
ln -sf "$S/corepack.js" "$B/corepack"
check "box with Node 26: succeeds" 0 "$(background)"
check "box with Node 26: a link whose target exists is kept" yes "$([ -L "$B/corepack" ] && echo yes || echo no)"
check "box with Node 26: no NodeSource run" 0 "$(count nodesource_runs)"

scenario pnpm_broken
check "pnpm does not run after corepack: the script fails" 1 "$(background STUB_PNPM_BROKEN=1)"
check "pnpm does not run after corepack: one line says why" \
  "ERROR: Node step: pnpm --version fails (node v26.0.0)" "$(grep '^ERROR:' "$S/out")"

scenario wrong_major
check "apt installs another major: the script fails" 1 "$(background STUB_INSTALL_MAJOR=22)"
check "apt installs another major: one line says why" \
  "ERROR: Node step: node is v22, wanted major 26" "$(grep '^ERROR:' "$S/out")"

# A plain re-run, as up.sh does it, beside what the background copy recorded.
recorded() { # <ok|failed>
  echo 999999 >"$S/crabbox-setup.pid"
  echo "$1" >"$S/crabbox-setup.status"
  echo "last line of the background log" >"$S/crabbox-setup.log"
}
scenario rerun_failed
half_installed
recorded failed
check "re-run after a recorded failure: runs again and succeeds" 0 "$(setup)"
check "re-run after a recorded failure: installed Node" 1 "$(lines nodejs "$S/apt")"

scenario rerun_ok_but_broken
half_installed
recorded ok
check "re-run, recorded ok on a half-installed box: succeeds" 0 "$(setup)"
check "re-run, recorded ok on a half-installed box: runs again" 1 "$(lines nodejs "$S/apt")"

scenario rerun_ok
healthy
recorded ok
check "re-run on a good box: succeeds" 0 "$(setup)"
check "re-run on a good box: skips" 1 "$(lines 'ran in the background' "$S/out")"
check "re-run on a good box: no NodeSource run" 0 "$(count nodesource_runs)"

[ "$fails" = 0 ] || { echo "$fails failed"; exit 1; }
echo "all passed"
