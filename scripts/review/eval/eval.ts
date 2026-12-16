#!/usr/bin/env node
// Replay the reviewer on golden cases (known bugs at a known commit) and score it.
// Every case reserves the full per-review cap before it starts, and the run stops
// before it could pass --max-total-usd.
//   node scripts/review/eval/eval.ts --max-total-usd 15 [--only id,id] [--out dir] [--proof]
// --proof runs every case with REVIEW_PROOF=observe (proof runs on, no verdict changed) and
// scores what they did; it needs `kubectl` and access to the review-proof pool. Without it the
// cases run with REVIEW_PROOF=off, whatever the environment says.

import { existsSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { BUDGET, MODELS } from "../config.ts";
import { git, run } from "../src/exec.ts";
import type { GoldenCase, Hit, ProofSummary, Score, Stage, StageDebug } from "../src/score.ts";
import { scoreCase, summarize } from "../src/score.ts";
import type { ReviewState } from "../src/types.ts";

const here = fileURLToPath(new URL(".", import.meta.url));
const { values: args } = parseArgs({
  options: {
    repo: { type: "string", default: process.env.GITHUB_REPOSITORY || "oxy-hq/oxygen-internal" },
    cases: { type: "string", default: join(here, "golden.json") },
    only: { type: "string" },
    "max-total-usd": { type: "string" },
    out: { type: "string" },
    graph: { type: "boolean", default: false },
    proof: { type: "boolean", default: false }
  }
});
// review.ts reads this when it loads, in the child process each case runs in.
process.env.REVIEW_PROOF = args.proof ? "observe" : "off";

const max = Number(args["max-total-usd"]);
if (!(max > 0))
  throw new Error("--max-total-usd is required: every case can spend up to the per-review cap");
const reserve = BUDGET.total + BUDGET.overshoot;
const only = args.only ? new Set(args.only.split(",")) : null;
const golden = JSON.parse(readFileSync(args.cases, "utf8")) as { cases: GoldenCase[] };
const cases = golden.cases.filter((c) => !only || only.has(c.id));
const work = mkdtempSync(join(tmpdir(), "review-eval-"));

/**
 * Per-pass `subtype` for each case, which `Score` does not carry.
 *
 * Without this an arm is uninterpretable. A pass stopped by its hard-coded dollar cap
 * (`BUDGET.general` 2.0, `lens` 0.75, `verify` 1.0, `recheck` 0.5) reports nothing, which looks
 * exactly like a model that found nothing -- so a low score cannot be attributed to the model
 * under test until every pass is known to have ended `"success"`. The Haiku-on-verify arm of
 * 2026-12-05 scored 2/4 and could not be read, because this was not recorded.
 */
const passLog = new Map<string, { name: string; subtype: string; cost: number; turns: number }[]>();

async function review(kase: GoldenCase, tree: string, out: string): Promise<Score> {
  const flags = [
    "--repo",
    args.repo,
    "--pr",
    String(kase.pr),
    "--head",
    kase.head,
    "--base",
    kase.base,
    "--fresh",
    "--out",
    out
  ];
  if (!args.graph) flags.push("--no-graph");
  const result = await run("node", [join(here, "..", "review.ts"), ...flags], {
    cwd: tree,
    allowFail: true
  });
  if (!existsSync(join(out, "state.json")))
    throw new Error(`review.ts exited ${result.code}: ${result.stderr.slice(-1500)}`);
  const state = JSON.parse(readFileSync(join(out, "state.json"), "utf8")) as ReviewState;
  const debugPath = join(out, "result.json");
  const debug = existsSync(debugPath)
    ? {
        ...(JSON.parse(readFileSync(debugPath, "utf8")) as Omit<StageDebug, "complete">),
        complete: state.status === "complete"
      }
    : undefined;
  const last = state.rounds.at(-1);
  passLog.set(
    kase.id,
    Object.entries(last?.passes ?? {}).map(([name, p]) => ({
      name,
      subtype: p.subtype,
      cost: p.cost,
      turns: p.turns
    }))
  );
  return scoreCase(kase, {
    debug,
    findings: state.findings.filter((f) => f.status === "open"),
    possible: state.possible ?? [],
    cost: state.rounds.at(-1)?.cost ?? 0,
    proofs: last?.proofs,
    verifyCost: last?.passes?.verify?.cost
  });
}

async function runCase(kase: GoldenCase): Promise<Score> {
  const tree = join(work, kase.id);
  await git(["fetch", "--no-tags", "origin", kase.head, kase.base]).catch(() => undefined);
  await git(["worktree", "add", "--detach", tree, kase.head]);
  try {
    return await review(kase, tree, join(work, `${kase.id}-out`));
  } catch (err) {
    return {
      id: kase.id,
      pr: kase.pr,
      hits: (kase.expect ?? []).map((e) => ({ what: e.what, result: "error", stage: "unknown" })),
      extra: [],
      cleanFalseAlarms: 0,
      cost: reserve,
      error: err instanceof Error ? err.message : String(err)
    };
  } finally {
    await git(["worktree", "remove", "--force", tree]).catch(() => undefined);
  }
}

const LOST: Record<Stage, string> = {
  posted: "posted",
  possible: "uncertain after verify",
  filtered: "dropped by a filter",
  rejected: "rejected by verify",
  "never-found": "no pass saw it",
  unknown: "stage unknown"
};
const describe = (h: Hit): string =>
  h.result === "missed" || h.result === "possible-only"
    ? `${h.result} (${LOST[h.stage]})`
    : h.result;

/** One line for the proof arm: what ran, whether it showed the known bugs, what it may have cost. */
function proofLine(p: ProofSummary): string {
  const outcomes = Object.entries(p.outcomes)
    .map(([k, n]) => `${n} ${k}`)
    .join(", ");
  const share = p.verifyCostShare === null ? "n/a" : `${p.verifyCostShare}%`;
  return (
    `proofs: ${p.runs} call(s) in ${p.cases} case(s) (${outcomes}); ` +
    `reproduced ${p.reproduced} of ${p.eligible} expected bug(s) in cases marked proof; ` +
    `pod time ${Math.round(p.podMs / 1000)}s; ` +
    `verify spend in those cases $${p.verifyCost} (${share} of the run, an upper bound on proof cost)`
  );
}

const scores: Score[] = [];
let spent = 0;
for (const kase of cases) {
  if (spent + reserve > max) {
    console.log(
      `stop: ${kase.id} would need $${reserve} reserved, $${(max - spent).toFixed(2)} left`
    );
    break;
  }
  const s = await runCase(kase);
  spent += s.cost;
  scores.push(s);
  const extra = s.extra.length ? ` · ${s.extra.length} other finding(s)` : "";
  console.log(
    `${s.id} (#${s.pr}) $${s.cost}: ${s.hits.map(describe).join(", ") || "clean case"}${extra}`
  );
  if (s.proofs) console.log(`  proofs: ${s.proofs.runs} (${JSON.stringify(s.proofs.outcomes)})`);
  const passes = passLog.get(s.id) ?? [];
  console.log(
    `  passes: ${passes.map((p) => `${p.name}=${p.subtype}($${p.cost})`).join(" ") || "none recorded"}`
  );
  const cutShort = passes.filter((p) => p.subtype !== "success");
  if (cutShort.length)
    console.log(
      `  WARNING: ${cutShort.map((p) => `${p.name} ended ${p.subtype}`).join(", ")} -- this case's score is not evidence about the model`
    );
}
const summary = summarize(scores);
console.log(JSON.stringify(summary, null, 2));
if (summary.proof) console.log(proofLine(summary.proof));
if (args.out)
  writeFileSync(
    args.out,
    JSON.stringify(
      { summary, models: MODELS, passes: Object.fromEntries(passLog), scores },
      null,
      2
    )
  );
