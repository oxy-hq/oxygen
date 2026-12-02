#!/usr/bin/env bash
# Runs on the laptop. Checks a cache that .github/workflows/crabbox-cache.yaml built on a pull request
# (the `check` job, archives kept as artifacts) the way a box uses one: leases a box, restores the
# archives into it, builds, and reports how many crates cargo compiled. At the commit the cache was
# built from, the answer must be 0; anything else means the CI build differs from a box's.
#
#   scripts/crabbox/verify-ci-cache.sh <run id> [<slug>]
#
# Needs AWS_PROFILE=oxy-playground, the laptop on the private network (up.sh), `gh` signed in, this
# checkout at the run's commit with a clean tree, and a `cargo fetch` here (up.sh copies the private git
# dependencies from the laptop before the restore replaces them). Costs one box for about 10 minutes;
# the box is stopped at the end unless KEEP_BOX=1.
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
trap 'rm -rf "$tmp"' EXIT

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
gh run download "$run" --repo "$repo" --name crabbox-cache.json --dir "$tmp"
built=$(cat "$tmp"/crabbox-cache.json 2>/dev/null || cat "$tmp"/*/crabbox-cache.json)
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

# A box with the tree and the toolchain and no cache.
CRABBOX_CACHE=none scripts/crabbox/up.sh --no-app "$slug"

echo "==> the box"
crabbox run --id "$slug" --no-hydrate --no-sync --shell \
  'echo "user $(id -un), home $HOME, $(. /etc/os-release && echo "$PRETTY_NAME"), $(uname -m)"; test ! -e /work/oxygen-internal/target || { echo "target/ already exists" >&2; exit 1; }'

# The restore, through the box's own prepare-workdir.sh (already pinned, so it only starts the restore).
# The URLs live about a minute: sign them right before the run that uses them.
urls=()
for id in "${ids[@]}"; do urls+=("$(signed_url "$id")"); done
crabbox run --id "$slug" --no-hydrate --no-sync --script scripts/crabbox/prepare-workdir.sh -- "${urls[@]}" 2>&1 |
  grep -v -E 'X-Amz-Signature|sig=|[?&]se=' || true
unset urls

echo "==> build at $commit, through the box's own build (syncs the tree as every box does)"
crabbox run --id "$slug" --no-hydrate --shell 'scripts/crabbox/build-app.sh' 2>&1 | tee "$tmp/build.log"
compiled=$(grep -c -E '^ *Compiling ' "$tmp/build.log" || true)
echo
grep -E '^ *Compiling |waited .* for the build cache restore|restore finished|source-mtimes:' "$tmp/build.log" || true
echo "RESULT: cargo compiled $compiled crates on a box restored from run $run (expected 0)"
[ "${KEEP_BOX:-}" = 1 ] || scripts/crabbox/down.sh "$slug"
[ "$compiled" = 0 ]
