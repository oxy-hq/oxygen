#!/usr/bin/env bash
# The fixture of the phase 0 smoke test (.github/workflows/review-proof-smoke.yaml): a scratch
# clone of this checkout with two commits on top of HEAD, and the test that shows the break.
#
#   scripts/review/proof-image/smoke-fixture.sh [<out-dir>]
#
#   base = HEAD + one commit adding a tiny module with a correct implementation
#   head = base + one commit breaking it
#
# Two modules, one per check the review can run, each reached the way a PR's own tests are:
#   vitest     web-app/src/libs/proof-smoke/clamp.ts       (pure TypeScript; web-app's node_modules
#              are warm in the real image through the root pnpm workspace)
#   rust_unit  crates/kernel/authz/src/proof_smoke.rs     (oxy-authz, in PROOF_WARM_CRATES; pure, no
#              database), declared by one appended `#[cfg(test)] mod` line in that crate's lib.rs
#
# It never rots as main moves: it adds new files, and the only edit to a tracked file is that one
# appended line. The tests are not committed: a proof adds its test file to the staged tree, so
# they sit beside the clone, in <out-dir>/tests, for proof-smoke.ts's --test-file.
#
# Prints KEY=value lines on stdout (progress goes to stderr), so a workflow appends them to
# $GITHUB_ENV: FIXTURE, BASE, HEAD, and the paths and predictions of both proofs.
set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$HERE/../../.." && pwd)"
OUT="${1:-$(mktemp -d)}"
FIXTURE="$OUT/fixture"
TESTS="$OUT/tests"

TS_SRC=web-app/src/libs/proof-smoke/clamp.ts
TS_TEST=web-app/src/libs/proof-smoke/clamp.test.ts
RS_SRC=crates/kernel/authz/src/proof_smoke.rs
RS_LIB=crates/kernel/authz/src/lib.rs
RS_MOD='#[cfg(test)] mod proof_smoke;'

log() { printf '%s\n' "$*" >&2; }

# git without the machine's own configuration (a global core.fsmonitor, signing, hooks) in the way.
fx() {
  GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null \
    git --no-pager -C "$FIXTURE" -c core.fsmonitor=false -c commit.gpgsign=false \
    -c core.hooksPath=/dev/null -c user.name=Smoke -c user.email=smoke@example.invalid "$@"
}

mkdir -p "$OUT" "$TESTS"
rm -rf "$FIXTURE"
log "scratch clone of $(git -C "$REPO_ROOT" rev-parse --short HEAD) in $FIXTURE"
# A path clone, not file://: it also works from a shallow checkout (the workflow's), hardlinking the
# objects instead of copying them.
GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null git clone -q --local --no-checkout "$REPO_ROOT" "$FIXTURE"
fx checkout -q --detach "$(git -C "$REPO_ROOT" rev-parse HEAD)"  # the checkout's HEAD, not the clone's default branch

for p in "$TS_SRC" "$TS_TEST" "$RS_SRC"; do
  [ ! -e "$FIXTURE/$p" ] || { echo "$p already exists: pick another fixture path" >&2; exit 1; }
done
[ -d "$FIXTURE/web-app" ] && [ -f "$FIXTURE/$RS_LIB" ] || { echo "web-app or $RS_LIB is gone" >&2; exit 1; }
tail -c1 "$FIXTURE/$RS_LIB" | od -An -c | grep -q '\\n' || printf '\n' >> "$FIXTURE/$RS_LIB"

# --- base: correct implementations ---
mkdir -p "$FIXTURE/$(dirname "$TS_SRC")"
cat >| "$FIXTURE/$TS_SRC" <<'TS'
/** A number held to [min, max]. Fixture of the review proof smoke test; nothing imports it. */
export function clampToRange(n: number, min: number, max: number): number {
  return Math.min(Math.max(n, min), max);
}
TS
cat >| "$FIXTURE/$RS_SRC" <<'RS'
//! Fixture of the review proof smoke test (scripts/review/proof-image/smoke-fixture.sh); nothing
//! outside tests calls it.

/// `num` out of `den` as a whole percentage, at most 100; 0 when `den` is 0.
pub(crate) fn percent(num: u32, den: u32) -> u32 {
    if den == 0 {
        return 0;
    }
    (num.saturating_mul(100) / den).min(100)
}
RS
printf '%s\n' "$RS_MOD" >> "$FIXTURE/$RS_LIB"
fx add "$TS_SRC" "$RS_SRC" "$RS_LIB"
fx commit -q -m "smoke fixture: clampToRange and percent, correct"
BASE="$(fx rev-parse HEAD)"

# --- head: the break ---
sed -i.bak 's|Math.min(Math.max(n, min), max)|Math.min(Math.max(n, min), max - 1)|' "$FIXTURE/$TS_SRC"
sed -i.bak 's|\.min(100)|.min(99)|' "$FIXTURE/$RS_SRC"
rm -f "$FIXTURE/$TS_SRC.bak" "$FIXTURE/$RS_SRC.bak"
if ! grep -q 'max - 1' "$FIXTURE/$TS_SRC" || ! grep -q 'min(99)' "$FIXTURE/$RS_SRC"; then
  echo "bug not injected" >&2; exit 1
fi
fx add "$TS_SRC" "$RS_SRC"
fx commit -q -m "smoke fixture: tighten the upper bound"
HEAD_SHA="$(fx rev-parse HEAD)"
log "base ${BASE:0:12}  head ${HEAD_SHA:0:12}"
fx diff --stat "$BASE" "$HEAD_SHA" >&2

# --- the tests, not committed ---
cat >| "$TESTS/clamp.test.ts" <<'TS'
import { expect, test } from "vitest";
import { clampToRange } from "./clamp.ts";

test("a value above the range is held to the maximum", () => {
  expect(
    clampToRange(15, 0, 10),
    "clampToRange: 15 in [0, 10] must clamp to the maximum 10"
  ).toBe(10);
});
TS
cat >| "$TESTS/proof_smoke_tests.rs" <<'RS'

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_of_a_full_ratio_is_one_hundred() {
        assert_eq!(percent(5, 5), 100, "percent: a full ratio must be one hundred");
    }
}
RS

cat <<ENV
FIXTURE=$FIXTURE
BASE=$BASE
HEAD=$HEAD_SHA
VITEST_FILE=$TS_TEST
VITEST_TEST=$TESTS/clamp.test.ts
VITEST_PREDICTED=must clamp to the maximum 10
RUST_FILE=$RS_SRC
RUST_TEST=$TESTS/proof_smoke_tests.rs
RUST_CRATE=oxy-authz
RUST_FILTER=test(percent_of_a_full_ratio_is_one_hundred)
RUST_PREDICTED=a full ratio must be one hundred
ENV
