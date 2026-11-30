#!/usr/bin/env bash
# Lives in scripts/crabbox/. Runs on the box: `crabbox run --id <slug> --no-hydrate --script scripts/crabbox/cargo.sh -- build -p oxy-server`
# Run every cargo command on the box through this, never bare `cargo`. It does three things bare cargo does not:
#   1. builds at the fixed path (see prepare-workdir.sh), so rustc's incremental caches are used;
#   2. sets CARGO_PROFILE_DEV_DEBUG=0, which is part of cargo's profile hash: a build without it shares
#      nothing with the artifacts on the box and compiles all 1,100 crates again;
#   3. restores source mtimes after the sync (see source-mtimes.py). Every sync stamps the files with the
#      laptop's mtimes; without this step cargo rebuilds every workspace crate, or skips one that changed.
set -euo pipefail
cd "$(pwd -P)"
# shellcheck disable=SC1091
. "$HOME/.cargo/env"
export CARGO_PROFILE_DEV_DEBUG=0
scripts/crabbox/wait-restore.sh
manifest=target/.source-mtimes.json
if [ -f "$manifest" ]; then
  python3 scripts/crabbox/source-mtimes.py apply "$manifest"
fi
cargo "$@"
# A box that built without a restored cache has no manifest yet. Start one from the tree that was just
# built, so that later syncs on this box are judged by content too.
[ -f "$manifest" ] || [ ! -d target ] || python3 scripts/crabbox/source-mtimes.py record "$manifest"
