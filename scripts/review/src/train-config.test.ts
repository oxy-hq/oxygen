import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { memberMessage, TESTED_TRAILER } from "./train.ts";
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
  assert.throws(
    () =>
      parseTrainConfig(
        CONFIG_TEXT.replace('  - ".github/workflows/mobile.yaml"', '  - ".github/workflows/*.yaml"')
      ),
    /not one workflow file/,
    "candidate_workflows names files, never a glob"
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

test("ci.yaml runs on a push to the candidate branch, and never on the train's scratch branch", () => {
  const ci = readFileSync(join(ROOT, ".github/workflows/ci.yaml"), "utf8");
  const on = ci.slice(0, ci.indexOf("\njobs:"));
  const push = on.slice(on.indexOf("\n  push:"), on.indexOf("\n  workflow_dispatch:"));
  const branches = [...push.matchAll(/^ {6}- (\S+)$/gm)].map((m) => m[1]);
  assert.ok(branches.includes(cfg.candidateBranch), `${cfg.candidateBranch} is not a push branch`);
  assert.ok(!branches.includes(`${cfg.candidateBranch}-build`), "the scratch branch runs CI");
  // The steps that diff name the branch to find their base; a renamed branch must move them.
  const named = [...ci.matchAll(/refs\/heads\/(merge-train\/[a-z0-9-]+)/g)].map((m) => m[1]);
  assert.ok(named.length >= 3, "the diff steps name the candidate branch");
  for (const b of named) assert.equal(b, cfg.candidateBranch);
});

// --- Workflows that may ride the candidate (drift) --------------------------------------

/** The top-level `on:` block of a workflow file, as lines. */
function onBlock(text: string): string[] {
  const lines = text.split("\n");
  const start = lines.findIndex((l) => /^on:/.test(l));
  if (start < 0) return [];
  const out = [lines[start] ?? ""];
  for (const l of lines.slice(start + 1)) {
    if (/^\S/.test(l)) break;
    out.push(l);
  }
  return out;
}

const unquote = (b: string) => b.trim().replace(/^["']|["']$/g, "");

/** The lines indented under `on[at]` (the `push:` key), down to its next sibling key. */
function pushBody(on: readonly string[], at: number): string[] {
  const push: string[] = [];
  for (const l of on.slice(at + 1)) {
    if (/^ {2}\S/.test(l)) break;
    push.push(l);
  }
  return push;
}

/** The items of a block list under a `branches:` key, skipping blank and comment lines. */
function listItems(lines: readonly string[]): string[] {
  const items: string[] = [];
  for (const l of lines) {
    if (/^\s*(#.*)?$/.test(l)) continue;
    const item = /^ {6}- (.+)$/.exec(l)?.[1];
    if (!item) break;
    items.push(unquote(item));
  }
  return items;
}

/** The branches a `push:` body filters to, inline or as a list; null when it names none. */
function pushBranches(push: readonly string[]): string[] | null {
  const inline = /^ {4}branches:\s*\[(.*)\]\s*$/m.exec(push.join("\n"))?.[1];
  if (inline !== undefined) return inline.split(",").map(unquote);
  const i = push.findIndex((l) => /^ {4}branches:\s*$/.test(l));
  return i < 0 ? null : listItems(push.slice(i + 1));
}

/** Whether a `push:` body with filters runs for `branch`. */
function pushBodyRunsFor(push: readonly string[], branch: string): boolean {
  const text = push.join("\n");
  if (/^ {4}branches-ignore:/m.test(text)) return true;
  const branches = pushBranches(push);
  if (branches === null) return !/^ {4}tags:/m.test(text);
  return branches.some((b) => pathMatcher(b).test(branch));
}

/**
 * Whether a push to `branch` would run this workflow, read conservatively: an inline
 * `on:` naming push, a `push:` with no filter, or a `branches-ignore:` all count as yes.
 * A `push:` filtered to tags alone never runs for a branch.
 */
function runsOnPushTo(text: string, branch: string): boolean {
  const on = onBlock(text);
  if (/^on:\s*\S/.test(on[0] ?? "")) return /push/.test(on[0] ?? "");
  const at = on.findIndex((l) => /^ {2}push:/.test(l));
  if (at < 0) return false;
  if (/^ {2}push:\s*\S/.test(on[at] ?? "")) return true;
  return pushBodyRunsFor(pushBody(on, at), branch);
}

test("candidate_workflows lists only workflows a push to the candidate branch never runs", () => {
  const ci = readFileSync(join(ROOT, ".github/workflows/ci.yaml"), "utf8");
  const called = [...ci.matchAll(/uses: \.\/(\.github\/workflows\/\S+)/g)].map((m) => m[1]);
  assert.ok(
    called.includes(".github/workflows/changesets.yaml"),
    "the ci.yaml reader found its calls"
  );
  const trust = [
    ".github/workflows/ci.yaml",
    ".github/workflows/merge-train.yaml",
    ".github/workflows/review-gate.yaml",
    ".github/workflows/claude-review.yaml",
    ".github/workflows/review-submitted.yaml"
  ];
  assert.ok(cfg.candidateWorkflows.length > 0);
  for (const path of cfg.candidateWorkflows) {
    const text = readFileSync(join(ROOT, path), "utf8");
    assert.ok(!trust.includes(path), `${path} decides what merges; it never rides`);
    assert.ok(!called.includes(path), `${path} is called by ci.yaml, so the candidate runs it`);
    for (const branch of [cfg.candidateBranch, `${cfg.candidateBranch}-build`])
      assert.ok(!runsOnPushTo(text, branch), `${path} runs on a push to ${branch}`);
  }
});

test("the push-trigger reader: no filter, an inline list, a list, tags alone", () => {
  const b = "merge-train/candidate";
  assert.equal(runsOnPushTo("on:\n  push:\n    paths:\n      - a/**\n", b), true);
  assert.equal(runsOnPushTo("on:\n  push:\n    branches: [main]\n", b), false);
  assert.equal(
    runsOnPushTo("on:\n  push:\n    branches:\n      - main\n      - 'merge-train/**'\n", b),
    true
  );
  assert.equal(runsOnPushTo('on:\n  push:\n    tags:\n      - "[0-9]+"\n', b), false);
  assert.equal(runsOnPushTo("on:\n  push:\n    branches-ignore: [main]\n", b), true);
  assert.equal(runsOnPushTo("on: [push, pull_request]\n", b), true);
  assert.equal(runsOnPushTo("on:\n  pull_request:\n", b), false);
  assert.equal(
    runsOnPushTo(readFileSync(join(ROOT, ".github/workflows/ci.yaml"), "utf8"), b),
    true
  );
});

test("main's CI skips only a tree the trailer names, and every job waits for that decision", () => {
  const ci = readFileSync(join(ROOT, ".github/workflows/ci.yaml"), "utf8");
  assert.ok(ci.includes(`s/^${TESTED_TRAILER}: `), "ci.yaml reads the train's trailer by name");
  const member = /grep -qE '(\^merge-train: [^']+)'/.exec(ci)?.[1];
  assert.ok(member, "ci.yaml checks the named commit is a candidate commit");
  assert.match(memberMessage(1, "a".repeat(40)).split("\n")[0] ?? "", new RegExp(member));
  const changesets = ci.slice(
    ci.indexOf("\n  changesets:"),
    ci.indexOf("uses: ./.github/workflows/changesets.yaml")
  );
  assert.match(changesets, /needs: \[train-tested\]/);
  assert.match(changesets, /!cancelled\(\) && needs\.train-tested\.outputs\.tested != 'true'/);
  // Every other job reaches the decision through changesets (cargo-test through jobs that do).
  for (const j of jobsOf(".github/workflows/ci.yaml"))
    if (!["train-tested", "changesets", "runner-labels"].includes(j.key)) {
      const body = ci.slice(ci.indexOf(`\n  ${j.key}:`) + 1);
      const needs = /^ {4}needs: \[([^\]]*)\]/m.exec(
        body.slice(0, body.search(/\n {2}[a-z0-9_-]+:\n/) + 1 || undefined)
      )?.[1];
      assert.ok(needs, `${j.key} needs nothing, so it would run on a tested tree`);
    }
});
