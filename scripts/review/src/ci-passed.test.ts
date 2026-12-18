// `CI passed` (ci.yaml's `ci-passed`) is the one check main's ruleset requires, so a
// job left out of its `needs` never blocks a merge, and a `CI passed` that goes green
// without running anything lets every merge through. These pin both.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "../../..");
const CI = readFileSync(join(ROOT, ".github/workflows/ci.yaml"), "utf8");

/** The jobs CI runs and a merge never waits for, each with why. */
const ADVISORY: Readonly<Record<string, string>> = {
  "custom-app-canary": "advisory since it was added",
  "sdk-typecheck": "a ratchet that reports, advisory since it was added",
  "agentic-tests": "continue-on-error while its cost and reliability are calibrated"
};

/** The job keys of ci.yaml, in order. */
function jobKeys(): string[] {
  const jobs = CI.slice(CI.indexOf("\njobs:\n"));
  return [...jobs.matchAll(/^ {2}([a-z0-9_-]+):\s*$/gm)].flatMap((m) => (m[1] ? [m[1]] : []));
}

/** A ci.yaml job's lines, from its key down to the next job's key. */
function ciJob(key: string): string {
  const at = CI.indexOf(`\n  ${key}:\n`);
  assert.ok(at >= 0, `ci.yaml has a ${key} job`);
  const body = CI.slice(at + 1);
  const end = body.slice(1).search(/\n {2}[a-z0-9_-]+:\n/);
  return end < 0 ? body : body.slice(0, end + 2);
}

/** The step of a job whose `if:` is exactly `cond`, down to the next step. */
function stepIf(job: string, cond: string): string | undefined {
  const at = job.indexOf(`if: ${cond}\n`);
  return at < 0 ? undefined : job.slice(at).split(/\n {6}- name:/)[0];
}

const needs = (): string[] =>
  /^ {4}needs: \[([^\]]*)\]/m
    .exec(ciJob("ci-passed"))?.[1]
    ?.split(",")
    .map((s) => s.trim()) ?? [];

test("every ci.yaml job is in CI passed's needs or advisory, so a new job is a decision", () => {
  const keys = jobKeys();
  assert.ok(
    keys.includes("cargo-test") && keys.includes("ci-passed"),
    "the job reader found the jobs"
  );
  const required = needs();
  assert.ok(required.length > 0, "ci-passed has an inline `needs` list");
  for (const key of keys.filter((k) => k !== "ci-passed")) {
    const isRequired = required.includes(key);
    const isAdvisory = key in ADVISORY;
    assert.ok(
      isRequired !== isAdvisory,
      `${key} must be in exactly one of ci-passed's needs and ADVISORY`
    );
  }
  for (const key of [...required, ...Object.keys(ADVISORY)])
    assert.ok(keys.includes(key), `${key} names no ci.yaml job`);
});

test("CI passed runs whatever its needs did, and a cancelled run is red", () => {
  // A skipped job satisfies a required check: with the implicit `success()`, one red
  // job would skip `ci-passed`, and the skip would let the merge through.
  const job = ciJob("ci-passed");
  assert.match(job, /^ {4}if: always\(\) && /m);
  assert.match(stepIf(job, "cancelled()") ?? "", /\n {10}exit 1$/m, "a step fails a cancelled run");
});

/**
 * The one PR CI may skip: oxyhelper's release PR, opened and pushed by the app. A
 * `release/` branch name alone is anyone's to push.
 */
const RELEASE_PR =
  "startsWith(github.head_ref, 'release/') && github.event.pull_request.user.login == 'oxyhelper[bot]' && github.actor == 'oxyhelper[bot]'";

test("CI passed is red on a PR whose changesets was skipped, unless it is the release app's", () => {
  // A draft is the usual skip. Its green would stand on the same commit once the PR is
  // marked ready, until the new run's CI passed reports: long enough to merge untested.
  const step = stepIf(
    ciJob("ci-passed"),
    `github.event_name == 'pull_request' && needs.changesets.result == 'skipped' && !(${RELEASE_PR})`
  );
  assert.ok(step, "ci-passed has a step for a PR whose changesets was skipped");
  assert.match(step, /\n {10}exit 1$/m, "and that step fails the job");
});

test("a release/ branch skips CI only when the release app opened and pushed it", () => {
  const tests = [...CI.matchAll(/'release\/'/g)].length;
  const exact = CI.split(RELEASE_PR).length - 1;
  assert.ok(exact >= 2, "changesets and ci-passed both name the release PR");
  assert.equal(tests, exact, "every `release/` test in ci.yaml is the whole release-PR rule");
  assert.ok(ciJob("changesets").includes(`!(${RELEASE_PR})`), "changesets skips only that PR");
});
