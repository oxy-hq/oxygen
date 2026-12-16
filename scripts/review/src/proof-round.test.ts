// Proof runs wired into a round: what the mode switch changes (nothing, when it is off), what
// `observe` and `promote` add, and that only the ledger the tool filled ever decides a proof.

import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import type { McpServerConfig } from "@anthropic-ai/claude-agent-sdk";
import * as config from "../config.ts";
import { parseUnifiedDiff } from "./diff.ts";
import { candidate, passResult, prMeta } from "./fixtures.ts";
import { applyVerification } from "./passes.ts";
import { buildPlan } from "./plan.ts";
import { fill, proofBlock, template, verifyPrompt } from "./prompts.ts";
import type { ProofRecord } from "./proof.ts";
import type { SandboxJob, SandboxResult, SandboxRunner } from "./proof-sandbox.ts";
import type { ProofToolOptions } from "./proof-tool.ts";
import { handleProve, PROVE_TOOL } from "./proof-tool.ts";
import { renderSummary } from "./render.ts";
import type { RoundInput } from "./round.ts";
import { runRound } from "./round.ts";
import { emptyState } from "./state.ts";
import type { PassResult, RunPass } from "./types.ts";

// verify.md as it was before proofs, byte for byte (git show HEAD~:scripts/review/prompts/verify.md).
const VERIFY_BEFORE_PROOFS =
  '# Verification pass\n\nOther reviewers of this pull request produced the candidate findings below. Some of them\nare wrong. Your job is to check each one against the code before anyone reads it.\n\nFor each candidate:\n\n1. Open the code at the cited place in the checkout (the PR head), and the change with\n   `git diff {{mergeBase}} {{head}} -- <file>`.\n2. Try to refute it. Is the described failure real? Is it caused by this PR\'s changes,\n   not pre-existing? Is it already handled somewhere: a caller, a guard, a type, a test,\n   a constraint?\n3. Decide:\n   - `confirmed`: you traced it and it holds.\n   - `rejected`: you found the concrete reason it is wrong, pre-existing, already\n     handled, or out of scope under the rules below. Say the reason in `reason`.\n   - `uncertain`: plausible, but the code did not let you settle it either way.\n4. Set `severity` by the rubric below. Correct it when the candidate over- or understates\n   the consequence. A request-path performance problem is never a nit.\n5. When two candidates are the same root cause, confirm the clearer one and set\n   `duplicate_of` on the other to its id.\n6. A candidate may carry a `suggestion`: the exact new text for its lines `line` to\n   `end_line`, which the author can commit in one click. Set `suggestion_ok` to true\n   only when replacing exactly those lines in the head with it fixes the problem, keeps\n   the code compiling and changes nothing else. Otherwise set it false: the finding is\n   still posted, with its fix in words.\n\nReject only with a reason from the code. "Seems unlikely" is `uncertain`, not\n`rejected`. Return exactly one result per candidate id.\n\n<candidates>\n{{candidates}}\n</candidates>\n\n{{rules}}\n\n{{context}}\n';

const PREDICTED = "assertion `left == right` failed: denies a member";
const LIB = "crates/kernel/authz/src/lib.rs";

const files = parseUnifiedDiff(`diff --git a/${LIB} b/${LIB}
--- a/${LIB}
+++ b/${LIB}
@@ -1,1 +1,3 @@
 a
+b
+c
`);

// A checkout with the one file the test appends to, so the tool's path check passes.
const checkout = mkdtempSync(join(tmpdir(), "proof-round-"));
mkdirSync(join(checkout, "crates/kernel/authz/src"), { recursive: true });
writeFileSync(join(checkout, LIB), "a\n");

const raw = (title: string, line: number, severity = "should_fix") => ({
  reasoning: "r",
  title,
  file: LIB,
  line,
  category: "authz",
  severity,
  confidence: 0.9,
  fix: "f",
  rule: ""
});

const load = (): RoundInput => ({
  meta: prMeta({ title: "t", body: "" }),
  head: "head2222222",
  mergeBase: "base111",
  plan: buildPlan({ files, config, exists: () => false, changedSince: null }),
  prev: emptyState(1, config.STATE_VERSION),
  reviewComments: [],
  since: null
});

const proveRequest = (cid: string) => ({
  cid,
  test: {
    path: LIB,
    content: "#[cfg(test)] mod proof { #[test] fn denies() {} }",
    apply: "append"
  },
  check: { kind: "rust_unit", crate: "oxy-authz", filter: "test(denies)" },
  predicted: PREDICTED
});

/** A runner that answers every run with a failure carrying the predicted text, or `result`. */
class Cluster implements SandboxRunner {
  jobs: SandboxJob[] = [];
  private readonly result: () => SandboxResult;
  constructor(result?: () => SandboxResult) {
    this.result =
      result ??
      (() => ({
        pod: "proof-1",
        head: { exit: 101, timedOut: false, tail: `panicked\n${PREDICTED}` },
        headFull: "full"
      }));
  }
  async run(job: SandboxJob): Promise<SandboxResult> {
    this.jobs.push(job);
    return this.result();
  }
}

type Spec = Parameters<RunPass>[0];
type Verdicts = Record<string, { verdict: string; severity?: string; proof?: string }>;

interface Script {
  /** Findings of the general pass; the lens finds nothing. */
  found: ReturnType<typeof raw>[];
  /** What the verifier says per candidate id. */
  verdicts: Verdicts;
  /** Candidate ids the verifier proves, in order, when it has the tool. */
  prove?: string[];
  /** The general and lens passes' cost, to push the verify pass against the budget. */
  cost?: number;
}

/** Runs a round against a scripted model; the verify pass calls `prove` through the real tool. */
async function run(
  script: Script,
  proof?: { mode: "off" | "observe" | "promote"; runner: SandboxRunner }
) {
  const specs: Spec[] = [];
  const prompts: string[] = [];
  let tool: ProofToolOptions | undefined;
  const serverFor = (o: ProofToolOptions): McpServerConfig => {
    tool = o;
    return { type: "sdk", name: "proof", instance: undefined } as unknown as McpServerConfig;
  };
  const runPass: RunPass = async <T>(spec: Spec): Promise<PassResult<T>> => {
    specs.push(spec);
    if (spec.name === "verify") {
      prompts.push(spec.prompt);
      // The model only proves when it was handed the tool.
      if (tool && spec.extraTools?.includes(PROVE_TOOL))
        for (const cid of script.prove ?? []) await handleProve(tool, proveRequest(cid));
      const ids = [...spec.prompt.matchAll(/"id": "(C\d+)"/g)].map((m) => m[1] as string);
      const results = ids.map((id) => ({
        id,
        reason: "x",
        severity: "should_fix",
        ...script.verdicts[id]
      }));
      return passResult<T>({ name: "verify", output: { results } as T, cost: 0.2 });
    }
    const findings = spec.name === "general" ? script.found : [];
    return passResult<T>({
      name: spec.name,
      output: { findings, not_reviewed: [] } as T,
      cost: script.cost ?? 0.4
    });
  };
  const out = await runRound({
    load: load(),
    repo: "o/r",
    runPass,
    cwd: checkout,
    graph: false,
    ...(proof ? { proof: { ...proof, serverFor } } : {})
  });
  return { out, specs, prompts, tool, verify: specs.find((s) => s.name === "verify") };
}

const two = [raw("Role check bypasses the guard", 2), raw("Unrelated cache key collision", 30)];
const uncertainThenConfirmed: Verdicts = {
  C1: { verdict: "uncertain" },
  C2: { verdict: "confirmed" }
};

// ---- off: nothing changes -------------------------------------------------------------

test("off: the verify pass gets no tool, the cap it had and the prompt it had; nothing new is stored", async () => {
  const boom = new Cluster(() => {
    throw new Error("a pod was claimed with proofs off");
  });
  const explicit = await run(
    { found: two, verdicts: uncertainThenConfirmed, prove: ["C1"] },
    { mode: "off", runner: boom }
  );
  const bare = await run({ found: two, verdicts: uncertainThenConfirmed, prove: ["C1"] });
  for (const r of [explicit, bare]) {
    const spec = r.verify;
    assert.ok(spec);
    assert.ok(!("mcp" in spec) && !("extraTools" in spec), "no proof option reaches the pass");
    assert.equal(spec.budgetUsd, config.BUDGET.verify);
    assert.ok(!/prove|Proof runs/.test(spec.prompt), "the prompt says nothing about proofs");
    assert.ok(!JSON.stringify(r.out.state).includes('"proof'), "no proof key in the state");
    assert.equal(r.out.view.proofs, undefined);
    assert.equal(r.out.view.proofNote, undefined);
    assert.ok(!("proofs" in r.out.view) && !("proofNote" in r.out.view));
    assert.ok(
      !renderSummary(r.out.state, r.out.view, { marker: "m", stateBlock: "" }).includes(
        "Proof runs"
      )
    );
  }
  assert.equal(boom.jobs.length, 0);
  // Same passes, same caps, same findings as a run that never heard of proofs: the default mode.
  assert.deepEqual(
    explicit.specs.map((s) => [s.name, s.budgetUsd]),
    bare.specs.map((s) => [s.name, s.budgetUsd])
  );
  assert.deepEqual(explicit.out.state.findings, bare.out.state.findings);
});

test("off: the verify prompt is byte for byte the one from before proofs", () => {
  const input = {
    candidates: [
      candidate({ cid: "C1", title: "t", file: LIB, line: 2 }),
      candidate({ cid: "C2" })
    ],
    context: "CONTEXT BLOCK",
    mergeBase: "base111",
    head: "head2222222",
    maxFindings: 12
  };
  const before = fill(VERIFY_BEFORE_PROOFS, {
    mergeBase: input.mergeBase,
    head: input.head,
    candidates: JSON.stringify(
      input.candidates.map((c) => ({
        id: c.cid,
        title: c.title,
        file: c.file,
        line: c.line,
        end_line: c.end_line,
        severity: c.severity,
        category: c.category,
        reasoning: c.reasoning,
        fix: c.fix
      })),
      null,
      1
    ),
    rules: fill(template("rules.md"), { maxFindings: 12 }),
    context: "CONTEXT BLOCK"
  });
  assert.equal(verifyPrompt(input), before);
  assert.equal(verifyPrompt({ ...input, proofMax: undefined }), before);
  const on = verifyPrompt({ ...input, proofMax: 3 });
  assert.notEqual(on, before);
  assert.equal(on.replace(proofBlock(3), ""), before, "the proof block only adds text");
  assert.equal(proofBlock(undefined), "");
  assert.equal(proofBlock(0), "");
  assert.match(on, /`prove`/);
  assert.match(on, /at most 3 in this round/);
  assert.match(on, /never reject one because a proof did not reproduce it/);
});

test("the tool is told the mode, and a deadline measured from the round's start", async () => {
  const before = Date.now();
  const obs = await run(
    { found: two, verdicts: uncertainThenConfirmed },
    { mode: "observe", runner: new Cluster() }
  );
  const after = Date.now();
  assert.equal(obs.tool?.mode, "observe");
  const at = obs.tool?.deadlineAt ?? 0;
  assert.ok(at >= before + config.PROOF_DEADLINE_MS && at <= after + config.PROOF_DEADLINE_MS);
  const promote = await run(
    { found: two, verdicts: uncertainThenConfirmed },
    { mode: "promote", runner: new Cluster() }
  );
  assert.equal(promote.tool?.mode, "promote");
});

// ---- observe: state, Coverage and metrics only ---------------------------------------

const strip = <T extends { proof?: unknown }>(items: T[]) =>
  items.map(({ proof: _p, ...rest }) => rest);

test("observe: a reproduced proof changes no verdict, severity or text; it is stored and shown in Coverage", async () => {
  const script = { found: two, verdicts: uncertainThenConfirmed, prove: ["C1", "C2"] };
  const off = await run(script);
  const cluster = new Cluster();
  const obs = await run(script, { mode: "observe", runner: cluster });
  // The verifier got the tool, a bigger cap carved out of the round's budget, and the guidance.
  assert.deepEqual(obs.verify?.extraTools, [PROVE_TOOL]);
  assert.ok(obs.verify?.mcp?.proof);
  assert.equal(obs.verify?.budgetUsd, config.BUDGET.verify + config.BUDGET.proof);
  assert.match(obs.verify?.prompt ?? "", /## Proof runs/);
  assert.equal(cluster.jobs.length, 2);
  // Nothing the author reads moved.
  assert.equal(obs.out.state.verdict, off.out.state.verdict);
  assert.deepEqual(strip(obs.out.state.findings), strip(off.out.state.findings));
  assert.deepEqual(strip(obs.out.state.possible), strip(off.out.state.possible));
  assert.deepEqual(obs.out.view.dropped, off.out.view.dropped);
  // The record of what ran is in the state.
  assert.equal(obs.out.state.possible[0]?.proof, "reproduced");
  assert.equal(obs.out.state.findings[0]?.proof?.outcome, "reproduced");
  assert.deepEqual(obs.out.state.rounds[0]?.proofs?.outcomes, { reproduced: 2 });
  assert.equal(obs.out.state.rounds[0]?.proofs?.runs, 2);
  const body = renderSummary(obs.out.state, obs.out.view, { marker: "m", stateBlock: "" });
  assert.match(body, /- Proof runs: 2 \(2 reproduced\)/);
});

test("a round whose verifier never proves anything writes no proof keys, even with proofs on", async () => {
  const r = await run(
    { found: two, verdicts: uncertainThenConfirmed },
    { mode: "observe", runner: new Cluster() }
  );
  assert.ok(!JSON.stringify(r.out.state).includes('"proof'));
  assert.equal(r.out.view.proofs, undefined);
});

// ---- promote: only a ledgered reproduction promotes ---------------------------------

test("promote: an uncertain should-fix whose proof reproduced becomes confirmed, and nothing else moves", async () => {
  const script = { found: two, verdicts: uncertainThenConfirmed, prove: ["C1"] };
  const off = await run(script);
  const r = await run(script, { mode: "promote", runner: new Cluster() });
  assert.equal(off.out.state.possible.length, 1);
  assert.equal(r.out.state.possible.length, 0);
  assert.deepEqual(
    r.out.state.findings.map((f) => [f.id, f.severity, f.proof?.outcome]),
    [
      ["F1", "should_fix", "reproduced"],
      ["F2", "should_fix", undefined]
    ]
  );
  assert.equal(r.out.state.verdict, "Needs changes");
  assert.ok(r.out.added.some((f) => f.title.startsWith("Role check") && f.proof?.test.content));
});

test("promote: an inconclusive, not reproduced or skipped proof promotes nothing", async () => {
  const results: Record<string, SandboxResult> = {
    inconclusive: {
      pod: "p",
      head: { exit: 101, timedOut: false, tail: "panicked: something else entirely" },
      headFull: ""
    },
    passing: { pod: "p", head: { exit: 0, timedOut: false, tail: "ok" }, headFull: "" },
    skipped: {
      pod: "",
      head: { exit: null, timedOut: false, tail: "" },
      headFull: "",
      skipped: "no proof cluster access"
    }
  };
  for (const [name, result] of Object.entries(results)) {
    const r = await run(
      { found: two, verdicts: uncertainThenConfirmed, prove: ["C1"] },
      { mode: "promote", runner: new Cluster(() => result) }
    );
    assert.equal(r.out.state.possible.length, 1, name);
    assert.equal(r.out.state.findings.length, 1, name);
  }
});

test("promote: a verdict the model attaches to a proof is ignored; a candidate it never proved has no record", async () => {
  // The model claims C1 reproduced, in its answer and in an extra field, but never called the tool.
  const claimed: Verdicts = {
    C1: { verdict: "uncertain", proof: "reproduced" },
    C2: { verdict: "uncertain", proof: "reproduced" }
  };
  const cluster = new Cluster();
  const r = await run({ found: two, verdicts: claimed }, { mode: "promote", runner: cluster });
  assert.equal(cluster.jobs.length, 0);
  assert.equal(r.out.state.findings.length, 0, "nothing promoted without a ledger record");
  assert.equal(r.out.state.possible.length, 2);
  assert.ok(r.out.state.possible.every((p) => p.proof === undefined));
  // One proved, one not: only the proved one has a record.
  const some = await run(
    { found: two, verdicts: claimed, prove: ["C1"] },
    { mode: "promote", runner: cluster }
  );
  assert.deepEqual(
    some.out.state.findings.map((f) => f.proof?.outcome),
    ["reproduced"]
  );
  assert.equal(some.out.state.possible.length, 1);
  assert.equal(some.out.state.possible[0]?.proof, undefined);
});

test("promote: a reproduced proof never rescues a rejected candidate or raises a nit", async () => {
  const verdicts: Verdicts = {
    C1: { verdict: "rejected" },
    C2: { verdict: "uncertain", severity: "nit" }
  };
  const r = await run(
    { found: two, verdicts, prove: ["C1", "C2"] },
    { mode: "promote", runner: new Cluster() }
  );
  assert.equal(r.out.state.findings.length, 0);
  assert.equal(r.out.state.possible.length, 0);
  assert.equal(r.out.state.verdict, "LGTM");
});

// ---- budget --------------------------------------------------------------------------

test("proofs on but no budget for them: the verifier runs on its own cap without the tool, and Coverage says so", async () => {
  // Two passes at 2.2 leave 1.6 of 6: room for verify (1.0 + overshoot) but not verify + proof.
  const r = await run(
    { found: two, verdicts: uncertainThenConfirmed, prove: ["C1"], cost: 2.2 },
    { mode: "observe", runner: new Cluster() }
  );
  assert.ok(r.verify);
  assert.ok(!("mcp" in r.verify) && !("extraTools" in r.verify));
  assert.equal(r.verify.budgetUsd, config.BUDGET.verify);
  assert.ok(!/Proof runs/.test(r.verify.prompt));
  assert.equal(r.out.view.proofNote, "no budget for proofs");
  assert.equal(r.out.state.rounds[0]?.proofs, undefined);
  assert.match(
    renderSummary(r.out.state, r.out.view, { marker: "m", stateBlock: "" }),
    /Proof runs not run: no budget for proofs/
  );
});

test("no should-fix or blocking candidate: proofs reserve nothing and offer nothing", async () => {
  const r = await run(
    {
      found: [raw("A nit about naming here", 2, "nit")],
      verdicts: { C1: { verdict: "confirmed", severity: "nit" } }
    },
    { mode: "observe", runner: new Cluster() }
  );
  assert.equal(r.verify?.budgetUsd, config.BUDGET.verify);
  assert.ok(!("mcp" in (r.verify ?? {})));
  assert.equal(r.out.view.proofNote, undefined);
});

// ---- applyVerification -----------------------------------------------------------------

const record = (outcome: ProofRecord["outcome"]): ProofRecord => ({
  outcome,
  reason: "r",
  check: { kind: "rust_unit", crate: "oxy-authz", filter: "test(x)" },
  command: "cargo nextest run",
  test: { path: LIB, content: "t" },
  digest: "d",
  pod: "p",
  ms: 5
});

test("applyVerification: only promote, only a reproduced proof, only an uncertain should-fix or blocking", () => {
  const cands = [
    candidate({ cid: "C1", severity: "should_fix" }),
    candidate({ cid: "C2", severity: "blocking" }),
    candidate({ cid: "C3", severity: "nit" })
  ];
  const verdicts = cands.map((c) => ({
    id: c.cid ?? "",
    reason: "r",
    verdict: "uncertain" as const,
    severity: c.severity
  }));
  const proofs = new Map(cands.map((c) => [c.cid ?? "", record("reproduced")]));
  const ids = (list: { cid?: string | undefined }[]) => list.map((c) => c.cid);
  for (const mode of [undefined, "off", "observe"] as const) {
    const v = applyVerification(cands, verdicts, proofs, mode);
    assert.deepEqual(ids(v.confirmed), [], String(mode));
    assert.deepEqual(ids(v.possible), ["C1", "C2"], String(mode));
    assert.ok(
      v.possible.every((c) => c.proof?.outcome === "reproduced"),
      "the record is attached in every mode"
    );
  }
  const p = applyVerification(cands, verdicts, proofs, "promote");
  assert.deepEqual(ids(p.confirmed), ["C1", "C2"]);
  assert.deepEqual(ids(p.rejected), ["C3"]);
  assert.ok(p.confirmed.every((c) => c.suggestion === undefined));
  const weak = new Map([["C1", record("inconclusive")]]);
  assert.deepEqual(ids(applyVerification(cands, verdicts, weak, "promote").confirmed), []);
  assert.deepEqual(ids(applyVerification(cands, verdicts, undefined, "promote").confirmed), []);
});

test("applyVerification without a verifier run keeps what it did, and a proven one is not 'unverified'", () => {
  const low = candidate({ cid: "C1", confidence: 0.6 });
  const plain = applyVerification([low], null);
  assert.equal(plain.possible[0]?.unverified, true);
  assert.equal(plain.possible[0]?.why, "not verified: the verifier did not run");
  assert.ok(!("proof" in (plain.possible[0] ?? {})));
  const proofs = new Map([["C1", record("reproduced")]]);
  assert.equal(applyVerification([low], null, proofs, "observe").possible.length, 1);
  const promoted = applyVerification([low], null, proofs, "promote");
  assert.equal(promoted.confirmed[0]?.proof?.outcome, "reproduced");
  assert.equal(promoted.confirmed[0]?.unverified, undefined);
});
