#!/usr/bin/env bash
# Runs on the laptop. Checks a cache that .github/workflows/crabbox-cache.yaml built on a pull request
# (the `check` job, archives kept as artifacts) the way a box uses one: leases a box, restores the
# archives into it, builds, and reports how many crates cargo compiled. At the commit the cache was
# built from, the answer must be 0 besides oxy-server (which embeds the web build every box redoes);
# anything else means the CI build differs from a box's.
#
#   scripts/crabbox/verify-ci-cache.sh <run id> [<slug>]
#
# Needs AWS_PROFILE=oxy-playground, the laptop on the private network (up.sh), `gh` signed in, this
# checkout at the run's commit with a clean tree, and a `cargo fetch` here (up.sh copies the private git
# dependencies from the laptop before the restore replaces them). Costs one box for about 10 minutes;
# the box is stopped when the script ends, failed or not, unless KEEP_BOX=1. REUSE_BOX=1 restores into
# the box for <slug> instead of leasing one: a box an earlier attempt kept with KEEP_BOX=1.
#
# The box gets no GitHub credential. GitHub answers an artifact download with a redirect to a signed
# URL valid for about a minute; the laptop asks for it and hands the box only that URL, as up.sh hands
# it presigned S3 URLs. The box's own restore (prepare-workdir.sh) streams it.
set -euo pipefail
run=${1:?usage: verify-ci-cache.sh <run id> [<slug>]}
[ -n "${AWS_PROFILE:-}" ] || { echo "AWS_PROFILE is not set. Run: export AWS_PROFILE=oxy-playground" >&2; exit 1; }
cd "$(git rev-parse --show-toplevel)"
# shellcheck source=scripts/crabbox/lib.sh
. scripts/crabbox/lib.sh
keep_laptop_awake
repo=$(gh repo view --json nameWithOwner --jq .nameWithOwner)
slug=${2:-$(printf '%s' "${USER:-dev}" | tr '[:upper:]' '[:lower:]' | tr -c 'a-z0-9\n-' '-')-cache-check}
tmp=$(mktemp -d "${TMPDIR:-/tmp}/verify-ci-cache.XXXXXX")
leased=0
# The box is stopped however this script ends, unless KEEP_BOX=1: a check that stops half way must
# not leave a box running.
cleanup() {
  rm -rf "$tmp"
  [ "$leased" = 0 ] || [ "${KEEP_BOX:-}" = 1 ] || scripts/crabbox/down.sh "$slug" || true
}
trap cleanup EXIT

artifact_id() { # <name>
  gh api "repos/$repo/actions/runs/$run/artifacts" --paginate \
    --jq ".artifacts[] | select(.name == \"$1\" and (.expired | not)) | .id" | head -1
}
# The signed URL GitHub redirects an artifact download to, without following it.
signed_url() { # <artifact id>
  GH_TOKEN=$(gh auth token) python3 - "$repo" "$1" <<'PY'
import os, sys, urllib.error, urllib.request
class Stop(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None
req = urllib.request.Request(f"https://api.github.com/repos/{sys.argv[1]}/actions/artifacts/{sys.argv[2]}/zip",
                             headers={"Authorization": f"Bearer {os.environ['GH_TOKEN']}",
                                      "Accept": "application/vnd.github+json"})
try:
    urllib.request.build_opener(Stop).open(req)
    sys.exit("expected a redirect to the artifact's storage")
except urllib.error.HTTPError as e:
    if e.code not in (301, 302, 303, 307) or not e.headers.get("Location"):
        sys.exit(f"artifact {sys.argv[2]}: HTTP {e.code}")
    print(e.headers["Location"])
PY
}

meta=$(artifact_id crabbox-cache.json)
[ -n "$meta" ] || { echo "run $run has no crabbox-cache.json artifact (expired after a day, or not a check run)" >&2; exit 1; }
# Through the signed URL: `gh run download` reads every artifact as a zip, and these are not zipped.
built=$(python3 -c 'import sys, urllib.request; sys.stdout.write(urllib.request.urlopen(sys.argv[1]).read().decode())' "$(signed_url "$meta")")
commit=$(json_field "$built" commit)
echo "cache from run $run: $built"
[ "$(git rev-parse HEAD)" = "$commit" ] || { echo "check out $commit first: the box syncs this checkout" >&2; exit 1; }
[ -z "$(git status --porcelain)" ] || { echo "the working tree has changes; the box would not build the cache's commit" >&2; exit 1; }
[ "$(json_field "$built" rust_key)" = "$(rust_key)" ] || { echo "the run's Rust differs from rust-toolchain.toml" >&2; exit 1; }
ids=()
for archive in $CRABBOX_CACHE_ARCHIVES; do
  id=$(artifact_id "$archive.tar.zst")
  [ -n "$id" ] || { echo "run $run has no $archive.tar.zst artifact" >&2; exit 1; }
  ids+=("$id")
done

# A box with the tree and the toolchain and no cache. REUSE_BOX=1: the box for <slug> already has them
# (an earlier attempt run with KEEP_BOX=1 leased it), so go straight to the restore. Without KEEP_BOX=1
# a failed attempt has already stopped its box, and the next attempt leases a new one.
leased=1
if [ "${REUSE_BOX:-}" = 1 ]; then
  # What an earlier check left: its target/ and its restore's markers (prepare-workdir.sh restores
  # into an empty box only).
  crabbox run --id "$slug" --no-hydrate --no-sync --shell \
    'rm -rf /work/oxygen-internal/target /tmp/crabbox-restore.pid /tmp/crabbox-restore.status /tmp/crabbox-restore.reported /tmp/crabbox-restore.started'
else
  CRABBOX_CACHE=none scripts/crabbox/up.sh --no-app "$slug"
fi

echo "==> the box"
crabbox run --id "$slug" --no-hydrate --no-sync --shell \
  'echo "user $(id -un), home $HOME, $(. /etc/os-release && echo "$PRETTY_NAME"), $(uname -m)"; test ! -e /work/oxygen-internal/target || { echo "target/ already exists" >&2; exit 1; }'

# The restore, through the box's own prepare-workdir.sh (already pinned, so it only starts the restore).
# The URLs live about a minute: sign them right before the run that uses them.
urls=()
for id in "${ids[@]}"; do urls+=("$(signed_url "$id")"); done
# The status that counts is crabbox's (PIPESTATUS[0]), not the filter's, which keeps the URLs off
# the terminal. --record-local=false keeps them out of the laptop's local run history too (up.sh).
set +e
crabbox run --id "$slug" --no-hydrate --no-sync --record-local=false --script scripts/crabbox/prepare-workdir.sh -- "${urls[@]}" 2>&1 |
  grep -v -E 'X-Amz-Signature|sig=|[?&]se='
rc=${PIPESTATUS[0]}
set -e
unset urls
[ "$rc" = 0 ] || { echo "starting the restore on the box failed (exit $rc)" >&2; exit 1; }

echo "==> build at $commit, through the box's own build (syncs the tree as every box does)"
# CARGO_LOG names, for each unit cargo rebuilds, the input it found changed: the first thing to read
# when the count is not 0. It is cargo's own logging, not an input to any fingerprint.
# A build that fails (the restore, the sync, a dependency) must not read as "compiled 0 crates": the
# status taken is the build's own (PIPESTATUS[0]), not the filters'.
set +e
crabbox run --id "$slug" --no-hydrate --shell \
  'CARGO_LOG=cargo::core::compiler::fingerprint=info scripts/crabbox/build-app.sh' 2>&1 | tee "$tmp/build.log" |
  grep -v -E 'INFO cargo::core::compiler::fingerprint'
rc=${PIPESTATUS[0]}
set -e
[ "$rc" = 0 ] || { echo "RESULT: the build on the box failed (exit $rc); nothing is proven" >&2; exit 1; }
# Distinct crates: crabbox can show a line twice. oxy-server is counted apart: it embeds web-app/dist,
# which every box builds again with vite (build-app.sh), and vite's output differs from CI's (the build
# time in version.json, and the chunk hashes with it), so it always compiles, in a few seconds, as on a
# box restored from refresh-cache.sh. Every other crate must be fresh.
crates=$(sed -n -E 's/^ *Compiling ([^ ]+) .*/\1/p' "$tmp/build.log" | sort -u)
server=$(grep -c -x oxy-server <<<"$crates" || true)
compiled=$(grep -v -c -x -e oxy-server -e '' <<<"$crates" || true)
echo
grep -E '^ *Compiling |waited .* for the build cache restore|restore finished|source-mtimes:' "$tmp/build.log" || true
if [ "$compiled" != 0 ]; then
  echo "why cargo rebuilt (the first units it found dirty, and the reason):"
  # Best effort, and never fatal: awk stops at 60 lines without the SIGPIPE a `| head` would raise
  # under pipefail. When crabbox passes no CARGO_LOG through, it prints nothing.
  awk '/fingerprint (dirty|error)|stale: /{n=4} n>0 && c<60 {print; n--; c++}' "$tmp/build.log" || true
fi
echo "RESULT: cargo compiled $compiled crates besides oxy-server (expected 0; oxy-server $([ "$server" = 1 ] && echo "too, for web-app/dist" || echo "not")) on a box restored from run $run"
[ "$compiled" = 0 ]
