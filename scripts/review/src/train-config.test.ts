import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import type { TrainConfig } from "./train-config.ts";
import { nameMatcher, parseSubset, parseTrainConfig, pathMatcher } from "./train-config.ts";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "../../..");
const CONFIG_TEXT = readFileSync(join(ROOT, ".github/merge-train.yml"), "utf8");
const cfg: TrainConfig = parseTrainConfig(CONFIG_TEXT);

// --- Config -----------------------------------------------------------------------------

test("the checked-in config parses, with every key", () => {
  assert.equal(cfg.label, "merge-train");
  assert.equal(cfg.mergeMethod, "squash");
  assert.deepEqual(cfg.statuses, ["review-gate", "roadmap", "high-risk-approval"]);
  assert.ok(cfg.checks.includes("Rust tests (*)"));
});

test("the config parser refuses what it cannot read rather than guessing", () => {
  assert.throws(() => parseSubset("checks: [a, b]\n"), /unsupported value/);
  assert.throws(() => parseSubset("  - orphan\n"), /outside a list/);
  assert.throws(() => parseSubset("label: a\nlabel: b\n"), /given twice/);
  assert.throws(() => parseSubset("Label: a\n"), /cannot read/);
  assert.throws(() => parseTrainConfig(`${CONFIG_TEXT}\nsurprise: 1\n`), /unknown key/);
  assert.throws(
    () => parseTrainConfig(CONFIG_TEXT.replace("merge_method: squash", "merge_method: yolo")),
    /merge_method/
  );
  assert.throws(
    () => parseTrainConfig(CONFIG_TEXT.replace("stall_minutes: 30", "stall_minutes: soon")),
    /positive integer/
  );
});

test("comments and quoting", () => {
  const raw = parseSubset("a: \"x # not a comment\" # a comment\nb:\n  - 'it''s'\n  - bare\n");
  assert.equal(raw.get("a"), "x # not a comment");
  assert.deepEqual(raw.get("b"), ["it's", "bare"]);
});

test("matchers: `*` in a check name, `**` and `*` in a path", () => {
  assert.ok(nameMatcher("Rust tests (*)").test("Rust tests (3/8)"));
  assert.ok(nameMatcher("Build oxy").test("Build oxy"));
  assert.ok(!nameMatcher("Build oxy").test("Build oxy 2"));
  assert.ok(pathMatcher(".github/**").test(".github/workflows/ci.yaml"));
  assert.ok(pathMatcher("Cargo.toml").test("Cargo.toml"));
  assert.ok(!pathMatcher("Cargo.toml").test("crates/core/Cargo.toml"));
  assert.ok(!pathMatcher("docs/*").test("docs/a/b.md"));
});

// --- The config against ci.yaml (drift) -------------------------------------------------

/** Job keys, or `name:`s, of a workflow file's jobs. */
function jobsOf(path: string): { key: string; name?: string; uses?: string }[] {
  const jobs: { key: string; name?: string; uses?: string }[] = [];
  let inJobs = false;
  for (const line of readFileSync(join(ROOT, path), "utf8").split("\n")) {
    if (/^\S/.test(line)) inJobs = line.startsWith("jobs:");
    if (!inJobs) continue;
    const key = /^ {2}([a-z0-9_-]+):\s*$/.exec(line)?.[1];
    if (key) jobs.push({ key });
    const job = jobs.at(-1);
    const name = /^ {4}name: (.+)$/.exec(line)?.[1];
    if (job && name) job.name = name.trim();
    const uses = /^ {4}uses: \.\/(\S+)/.exec(line)?.[1];
    if (job && uses) job.uses = uses;
  }
  return jobs;
}

/** Check-run names ci.yaml produces: each job's name, and `<caller> / <job>` for a reusable call. */
function ciCheckNames(): string[] {
  return jobsOf(".github/workflows/ci.yaml").flatMap((j) => {
    const name = j.name ?? j.key;
    if (!j.uses) return [name];
    return jobsOf(j.uses).map((c) => `${name} / ${c.name ?? c.key}`);
  });
}

test("every required check names a job ci.yaml runs, so a rename cannot stall the train", () => {
  const names = ciCheckNames();
  assert.ok(names.includes("Build oxy"), "the ci.yaml reader found the jobs");
  for (const pattern of [...cfg.checks, ...cfg.mustSucceed]) {
    const re = nameMatcher(pattern);
    assert.ok(
      names.some((n) => re.test(n)),
      `${pattern} matches no job in ci.yaml`
    );
  }
});

test("the advisory jobs exist, and no required pattern catches one", () => {
  const names = ciCheckNames();
  for (const ignored of cfg.ignored) {
    const advisory = names.filter((n) => nameMatcher(ignored).test(n));
    assert.ok(advisory.length > 0, `${ignored} matches no ci.yaml job`);
    for (const pattern of [...cfg.checks, ...cfg.mustSucceed])
      for (const name of advisory)
        assert.ok(!nameMatcher(pattern).test(name), `${pattern} catches advisory ${name}`);
  }
});

test("every ci.yaml job is either required or ignored, so a new job is a decision", () => {
  const patterns = [...cfg.checks, ...cfg.mustSucceed, ...cfg.ignored].map(nameMatcher);
  for (const name of ciCheckNames())
    assert.ok(
      patterns.some((re) => re.test(name)),
      `${name} is in neither checks nor ignored`
    );
});
