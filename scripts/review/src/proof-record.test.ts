// What a proof leaves behind: the inline comment (promote only), the stored state, the weekly
// metrics and the eval score. The round that makes the records is proof-round.test.ts.

import assert from "node:assert/strict";
import { test } from "node:test";
import * as config from "../config.ts";
import { finding, must, prMeta, reviewState, round } from "./fixtures.ts";
import { aggregate, prRecord } from "./metrics.ts";
import type { ProofRecord } from "./proof.ts";
import { postInline } from "./publish.ts";
import { renderInline, renderSummary } from "./render.ts";
import { renderReport } from "./report.ts";
import { scoreCase, summarize } from "./score.ts";
import { compactForStorage, decodeState, emptyState, encodeState } from "./state.ts";
import type { GitHub, ReviewState } from "./types.ts";

const TEST_CODE =
  '#[cfg(test)]\nmod proof {\n    #[test]\n    fn denies() { assert!(false, "denies a member"); }\n}';

const proof = (o: Partial<ProofRecord> = {}): ProofRecord => ({
  outcome: "reproduced",
  reason: "the test failed with the predicted text",
  check: { kind: "rust_unit", crate: "oxy-authz", filter: "test(denies)" },
  command: "cargo nextest run -p oxy-authz --lib -E 'test(denies)'",
  test: { path: "crates/kernel/authz/src/lib.rs", content: TEST_CODE },
  digest: "a".repeat(64),
  pod: "proof-1",
  ms: 4200,
  ...o
});

// ---- the inline comment -------------------------------------------------------------

test("an inline comment carries the reproducing test only when asked to, and only if it reproduced", () => {
  const f = finding({ proof: proof() });
  const plain = renderInline(f);
  assert.ok(!plain.includes("Reproducing test"), "observe posts no test");
  const promoted = renderInline(f, { proof: true });
  assert.match(promoted, /<details><summary>Reproducing test<\/summary>/);
  assert.match(promoted, /appended to `crates\/kernel\/authz\/src\/lib\.rs`/);
  assert.match(promoted, /```rust\n#\[cfg\(test\)\]/);
  assert.match(promoted, /Ran: `cargo nextest run -p oxy-authz --lib -E 'test\(denies\)'`/);
  assert.ok(promoted.includes("<!-- oxy-review:finding F1 -->"));
  for (const outcome of ["inconclusive", "not_reproduced", "skipped"] as const)
    assert.ok(
      !renderInline(finding({ proof: proof({ outcome }) }), { proof: true }).includes("Reproducing")
    );
  assert.equal(
    renderInline(finding(), { proof: true }),
    renderInline(finding()),
    "no proof, no change"
  );
});

test("a test with backticks in it cannot close its own fence", () => {
  const f = finding({
    proof: proof({
      test: { path: "a.test.ts", content: "const s = ```x```;" },
      check: { kind: "vitest", package: ".", file: "a.test.ts" }
    })
  });
  const body = renderInline(f, { proof: true });
  assert.match(body, /````ts\nconst s = ```x```;\n````/);
  assert.match(body, /a new file, `a\.test\.ts`/);
});

test("postInline sends the test only in promote mode", async () => {
  const sent: string[] = [];
  const gh: Pick<GitHub, "createReview" | "listReviewComments"> = {
    createReview: async (_r, _n, review) => {
      for (const c of review.comments as { body: string }[]) sent.push(c.body);
      return { id: 1 };
    },
    listReviewComments: async () => []
  };
  const picks = [{ finding: finding({ proof: proof() }), line: 3, suggest: false }];
  const base = { gh, repo: "o/r", pr: 1, head: "abc", picks, summaryUrl: undefined };
  await postInline(base);
  await postInline({ ...base, proof: true });
  assert.ok(!must(sent[0]).includes("Reproducing test"));
  assert.ok(must(sent[1]).includes("Reproducing test"));
});

test("Coverage names the proofs: how many ran and how each ended, only outcomes that happened", () => {
  const state = {
    ...emptyState(1, config.STATE_VERSION),
    status: "complete" as const,
    verdict: "LGTM" as const
  };
  const view = (proofs?: Parameters<typeof renderSummary>[1]["proofs"]) =>
    renderSummary(
      state,
      { cost: 0, ms: 0, ...(proofs ? { proofs } : {}) },
      { marker: "m", stateBlock: "" }
    );
  assert.match(
    view({
      runs: 4,
      ms: 1,
      outcomes: { reproduced: 1, inconclusive: 1, not_reproduced: 1, skipped: 1 }
    }),
    /- Proof runs: 4 \(1 reproduced, 1 inconclusive, 1 not reproduced, 1 skipped\)/
  );
  assert.match(view({ runs: 2, ms: 1, outcomes: { skipped: 2 } }), /- Proof runs: 2 \(2 skipped\)/);
  assert.ok(!view().includes("Proof runs"));
});

// ---- the stored state ---------------------------------------------------------------

test("the state round-trips with a proof, and an old state without one still decodes", () => {
  const withProof = reviewState({
    v: config.STATE_VERSION,
    findings: [finding({ proof: proof() })]
  });
  const back = decodeState(encodeState(withProof), config.STATE_VERSION);
  assert.deepEqual(back?.findings[0]?.proof, proof());
  const old = reviewState({ v: config.STATE_VERSION, findings: [finding()], rounds: [round()] });
  const decoded = decodeState(encodeState(old), config.STATE_VERSION);
  assert.equal(decoded?.findings[0]?.proof, undefined);
  assert.ok(!JSON.stringify(compactForStorage(old)).includes("proof"));
});

test("storage keeps a proof's trace, and sheds its test and command when closed or lean", () => {
  const big = proof({ test: { path: "a.rs", content: "x".repeat(10_000) } });
  const state = reviewState({
    findings: [
      finding({ id: "F1", proof: big }),
      finding({ id: "F2", status: "fixed", proof: big })
    ]
  });
  const [open, closed] = compactForStorage(state).findings;
  assert.equal(open?.proof?.test.content.length, 3000, "an open finding keeps a clipped test");
  assert.equal(open?.proof?.command, big.command);
  assert.equal(closed?.proof?.test.content, "");
  assert.equal(closed?.proof?.command, "");
  for (const f of compactForStorage(state, { lean: true }).findings) {
    assert.equal(f.proof?.test.content, "");
    assert.equal(f.proof?.digest, big.digest, "the digest and pod stay, so a run can be traced");
    assert.equal(f.proof?.pod, "proof-1");
    assert.equal(f.proof?.outcome, "reproduced");
    assert.equal(f.proof?.test.path, "a.rs");
  }
});

// ---- metrics and the weekly report --------------------------------------------------

function recordWith(state: ReviewState) {
  return prRecord({
    pr: prMeta({ number: 7, merged_at: "2026-12-10T00:00:00Z" }),
    comments: [
      {
        user: { login: "github-actions[bot]", type: "Bot" },
        body: `${config.SUMMARY_MARKER}\n${encodeState(state)}`
      }
    ],
    reviewComments: [],
    reviews: [],
    files: [],
    lastCommitAt: null,
    config
  });
}

const proofState = (): ReviewState => ({
  ...emptyState(7, config.STATE_VERSION),
  head: "head",
  status: "complete",
  verdict: "Needs changes",
  findings: [
    finding({ id: "F1", status: "fixed", proof: proof() }),
    finding({ id: "F2", status: "open", proof: proof({ outcome: "inconclusive" }) }),
    finding({ id: "F3", status: "fixed" }),
    finding({ id: "F4", status: "open" })
  ],
  rounds: [
    round({ cost: 1, proofs: { runs: 2, ms: 9000, outcomes: { reproduced: 1, inconclusive: 1 } } }),
    round({ cost: 1, proofs: { runs: 1, ms: 3000, outcomes: { skipped: 1 } } })
  ]
});

test("metrics: a proof row of runs and pod time, and the addressed rate split by outcome", () => {
  const rec = recordWith(proofState());
  assert.deepEqual(
    rec.findings.map((f) => f.proof),
    ["reproduced", "inconclusive", undefined, undefined]
  );
  const agg = aggregate([rec]);
  assert.equal(agg.byPass.proof?.runs, 3);
  assert.equal(agg.byPass.proof?.ms, 12_000);
  assert.equal(
    agg.byPass.proof?.cost,
    0,
    "a proof run costs the verify pass's tokens, not its own"
  );
  assert.equal(agg.proof.ran, 2);
  assert.deepEqual([agg.proof.reproduced.n, agg.proof.reproduced.addressed], [1, 1]);
  assert.deepEqual([agg.proof.rest.n, agg.proof.rest.addressed], [3, 1]);
  const report = renderReport({ agg, escapes: [], window: { from: "a", to: "b" } });
  assert.match(
    report,
    /Proof runs: 2 finding\(s\) had one; reproduced 1 \(100% addressed\), all others 3 \(33% addressed\)\. Pod time 12s over 3 call\(s\)\./
  );
  assert.match(report, /\| proof \| 3 \| \$0\.00 \|/);
});

test("metrics: with no proof run the report has no proof line and no proof row", () => {
  const state = {
    ...proofState(),
    rounds: [round({ cost: 1 })],
    findings: [finding({ id: "F1" })]
  };
  const agg = aggregate([recordWith(state)]);
  assert.equal(agg.byPass.proof, undefined);
  assert.equal(agg.proof.ran, 0);
  assert.ok(
    !renderReport({ agg, escapes: [], window: { from: "a", to: "b" } }).includes("Proof runs")
  );
});

// ---- the eval score -----------------------------------------------------------------

test("score: whether an expected bug's finding reproduced, and what proofs cost", () => {
  const kase = (id: string, proofFlag: boolean) => ({
    id,
    pr: 1,
    base: "b",
    head: "h",
    ...(proofFlag ? { proof: true } : {}),
    expect: [{ file: "a.rs", line: 10, severity: "should_fix" as const, what: "bug" }]
  });
  const found = { file: "a.rs", line: 10, severity: "should_fix" as const, title: "t" };
  const a = scoreCase(kase("a", true), {
    findings: [{ ...found, proof: proof() }],
    possible: [],
    cost: 2,
    proofs: { runs: 1, ms: 5000, outcomes: { reproduced: 1 } },
    verifyCost: 0.5
  });
  const b = scoreCase(kase("b", true), {
    findings: [],
    possible: [{ file: "a.rs", line: 10, title: "t", proof: "inconclusive" }],
    cost: 2,
    proofs: { runs: 1, ms: 1000, outcomes: { inconclusive: 1 } },
    verifyCost: 0.5
  });
  const c = scoreCase(kase("c", false), { findings: [found], possible: [], cost: 1 });
  assert.equal(a.hits[0]?.proof, "reproduced");
  assert.equal(b.hits[0]?.proof, "inconclusive");
  assert.ok(!("proof" in (c.hits[0] ?? {})) && !("proofs" in c));
  const s = summarize([a, b, c]);
  assert.deepEqual(s.proof, {
    cases: 2,
    runs: 2,
    outcomes: { reproduced: 1, inconclusive: 1 },
    eligible: 2,
    reproduced: 1,
    podMs: 6000,
    verifyCost: 1,
    verifyCostShare: 20
  });
  assert.equal(summarize([c]).proof, undefined);
});

test("score: a proof flag on one expected bug makes only that bug eligible", () => {
  const bug = (line: number, proofFlag: boolean) => ({
    file: "a.rs",
    line,
    severity: "should_fix" as const,
    what: `bug at ${line}`,
    ...(proofFlag ? { proof: true } : {})
  });
  const kase = { id: "d", pr: 1, base: "b", head: "h", expect: [bug(10, true), bug(200, false)] };
  const d = scoreCase(kase, {
    findings: [
      { file: "a.rs", line: 10, severity: "should_fix", title: "t", proof: proof() },
      { file: "a.rs", line: 200, severity: "should_fix", title: "u" }
    ],
    possible: [],
    cost: 1,
    proofs: { runs: 1, ms: 1000, outcomes: { reproduced: 1 } }
  });
  assert.deepEqual(
    d.hits.map((h) => h.provable ?? false),
    [true, false]
  );
  assert.deepEqual([summarize([d]).proof?.eligible, summarize([d]).proof?.reproduced], [1, 1]);
});
