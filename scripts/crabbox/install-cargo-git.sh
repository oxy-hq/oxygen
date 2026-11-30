#!/usr/bin/env bash
# Runs on the box (lives in scripts/crabbox/). Extract pre-seeded cargo git databases into $HOME/.cargo.
# Usage: install-cargo-git.sh <tarball>. Idempotent. Verifies every git/db/* directory in the tarball.
set -euo pipefail
tarball=${1:?usage: install-cargo-git.sh <cargo-git-db.tar.gz>}
mkdir -p "$HOME/.cargo"
tar -C "$HOME/.cargo" -xzf "$tarball"
dirs=$(tar -tzf "$tarball" | sed -n 's#^\(\./\)\?\(git/db/[^/]*\)/.*#\2#p' | sort -u)
[ -n "$dirs" ] || { echo "no git/db/* directories in $tarball" >&2; exit 1; }
for d in $dirs; do
  [ -d "$HOME/.cargo/$d" ] || { echo "missing $d" >&2; exit 1; }
  echo "$d"
done
