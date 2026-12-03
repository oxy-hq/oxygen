import assert from "node:assert/strict";
import { test } from "node:test";
import { HIGH_RISK } from "../config.ts";
import { parseCodeowners } from "./codeowners.ts";
import { touchedAreas } from "./gate.ts";
import type {
  Candidate,
  CheckRun,
  GitCommit,
  HeadReview,
  MainDelta,
  PrCommit,
  Rider,
  StatusEntry,
  StatusRun
} from "./train.ts";
import {
  COMMENT_MARKER,
  canRide,
  ciSkipsPr,
  decide,
  EVERYTHING,
  evaluateChecks,
  headApproval,
  labeledByPerson,
  lastDeparture,
  memberMessage,
  order,
  parseCandidate,
  planCandidate,
  squashBody,
  staleness,
  TESTED_TRAILER,
  testedTrailer,
  unitOf
} from "./train.ts";
import {
  behind,
  CI,
  candidateRun,
  cfg,
  GATE_RUN,
  gateStatus,
  greenRuns,
  greenStatuses,
  HEAD,
  input,
  labeled,
  minutesLater,
  ok,
  outageRuns,
  PR_RUN,
  pr,
  run,
  skipped,
  upToDate,
  webOnlyRuns
} from "./train-fixtures.ts";

// --- Crate units and overlap ------------------------------------------------------------

test("files map to crate units the way we do it by hand", () => {
  assert.equal(unitOf("crates/core/src/lib.rs", cfg), "crates/core");
  assert.equal(unitOf("crates/api-github/Cargo.toml", cfg), "crates/api-github");
  assert.equal(unitOf("crates/agentic/runtime/src/lib.rs", cfg), "crates/agentic/runtime");
  assert.equal(unitOf("crates/agentic/core/src/a.rs", cfg), "crates/agentic/core");
  assert.equal(unitOf("crates/integration/looker/src/a.rs", cfg), "crates/integration/looker");
  assert.equal(
    unitOf("crates/infrastructure/semantic/x.rs", cfg),
    "crates/infrastructure/semantic"
  );
  assert.equal(unitOf("crates/agentic/CLAUDE.md", cfg), "crates/agentic");
  assert.equal(unitOf("web-app/src/main.tsx", cfg), null);
  assert.equal(unitOf("crates/README.md", cfg), null);
  for (const p of [
    "Cargo.lock",
    "Cargo.toml",
    "crates/workspace-hack/Cargo.toml",
    "scripts/ci/crate-layers.toml",
    ".github/workflows/ci.yaml"
  ])
    assert.equal(unitOf(p, cfg), EVERYTHING, p);
});

test("stale with no shared crate merges without a refresh", () => {
  const s = staleness(pr(), behind(["crates/git/src/a.rs", "web-app/src/a.tsx"]), cfg);
  assert.equal(s.refresh, false);
  assert.match(s.why, /3 commits behind main, no shared crate/);
});

test("a shared crate on main since the merge base forces a refresh", () => {
  const s = staleness(pr(), behind(["crates/core/src/other.rs"]), cfg);
  assert.equal(s.refresh, true);
  assert.match(s.why, /main changed crates\/core/);
});

test("sibling agentic crates do not overlap; the same one does", () => {
  const mine = pr({ files: [{ filename: "crates/agentic/runtime/src/a.rs" }] });
  assert.equal(staleness(mine, behind(["crates/agentic/llm/src/b.rs"]), cfg).refresh, false);
  assert.equal(staleness(mine, behind(["crates/agentic/runtime/src/b.rs"]), cfg).refresh, true);
});

test("a rename's old path counts on both sides", () => {
  const delta: MainDelta = {
    behindBy: 1,
    files: [{ filename: "crates/git/src/a.rs", previous_filename: "crates/core/src/a.rs" }],
    complete: true
  };
  assert.equal(staleness(pr(), delta, cfg).refresh, true);
});

test("always-refresh paths overlap everything, on main or in the PR", () => {
  const webPr = pr({ files: [{ filename: "web-app/src/a.tsx" }] });
  assert.equal(staleness(webPr, behind(["Cargo.lock"]), cfg).refresh, true);
  const lockPr = pr({ files: [{ filename: ".github/workflows/x.yaml" }] });
  assert.equal(staleness(lockPr, behind(["web-app/src/a.tsx"]), cfg).refresh, true);
});

test("up to date never refreshes, even for always-refresh paths", () => {
  assert.equal(
    staleness(pr({ files: [{ filename: "Cargo.lock" }] }), upToDate, cfg).refresh,
    false
  );
});

test("a capped listing on either side refreshes rather than guessing", () => {
  assert.equal(staleness(pr(), behind(["web-app/a.ts"], { complete: false }), cfg).refresh, true);
  assert.equal(
    staleness(pr({ filesComplete: false }), behind(["web-app/a.ts"]), cfg).refresh,
    true
  );
});

// --- Required checks --------------------------------------------------------------------

test("all green, and CI's own skips pass", () => {
  assert.deepEqual(evaluateChecks(greenRuns(), greenStatuses, cfg, true).red, []);
  const web = evaluateChecks(webOnlyRuns(), greenStatuses, cfg, true);
  assert.deepEqual(web.red, []);
  assert.deepEqual(web.waiting, []);
});

test("a missing required check is waited for, never taken as skipped", () => {
  const runs = greenRuns().filter((r) => r.name !== "Build oxy");
  assert.deepEqual(evaluateChecks(runs, greenStatuses, cfg, true).waiting, [
    "Build oxy (not reported)"
  ]);
});

test("a skipped must-succeed check is red: a failed changesets skips everything", () => {
  const runs = [skipped("Changesets / changesets"), ...webOnlyRuns().slice(1)];
  assert.deepEqual(evaluateChecks(runs, greenStatuses, cfg, true).red, [
    "Changesets / changesets: skipped"
  ]);
});

test("one red shard is red; cancelled and timed out are red", () => {
  const runs = [
    ...greenRuns(),
    { ...run("Rust tests (3/8)", "completed", "failure"), id: 2 },
    { ...run("Build oxy", "completed", "cancelled"), id: 2 }
  ];
  const r = evaluateChecks(runs, greenStatuses, cfg, true).red;
  assert.ok(r.includes("Rust tests (3/8): failure"));
  assert.ok(r.includes("Build oxy: cancelled"));
});

test("the advisory canary failing changes nothing", () => {
  const runs = [
    ...greenRuns(),
    run("Custom-app canary (checkpoint 1)", "completed", "failure"),
    run("SDK typecheck (ratchet)", "completed", "failure")
  ];
  assert.equal(decide(input({ checkRuns: runs }), cfg).action, "merge");
});

test("statuses: pending waits, failure is red, missing is waited for", () => {
  const statuses: StatusEntry[] = [
    gateStatus("review-gate", "failure"),
    gateStatus("roadmap", "pending")
  ];
  const r = evaluateChecks(greenRuns(), statuses, cfg, true);
  assert.deepEqual(r.red, ["review-gate: failure"]);
  assert.deepEqual(r.waiting, ["roadmap", "high-risk-approval (not reported)"]);
});

test("a docs-only PR gets no CI run, so only the statuses are required", () => {
  const docs = pr({ files: [{ filename: "internal-docs/code-review.md" }] });
  assert.equal(decide(input({ pr: docs, checkRuns: [] }), cfg).action, "merge");
});

// --- Trust: who may vouch for a check -----------------------------------------------------

test("a spoofed status from another creator is ignored, and the gate bot's own one still counts", () => {
  const spoof = (context: string, login: string): StatusEntry => ({
    context,
    state: "success",
    creator: { login },
    run: GATE_RUN
  });
  const statuses = [spoof("review-gate", "mallory"), spoof("high-risk-approval", "some-app[bot]")];
  const r = evaluateChecks(greenRuns(), statuses, cfg, true);
  assert.deepEqual(r.waiting, [
    "review-gate (not reported)",
    "roadmap (not reported)",
    "high-risk-approval (not reported)"
  ]);
  // Newest first: a spoofed success posted after the gate's failure does not hide it.
  const newerSpoof = [
    spoof("review-gate", "mallory"),
    gateStatus("review-gate", "failure"),
    ...greenStatuses.filter((x) => x.context !== "review-gate")
  ];
  assert.deepEqual(evaluateChecks(greenRuns(), newerSpoof, cfg, true).red, [
    "review-gate: failure"
  ]);
});

test("a check run from another app or another workflow file is not a required check", () => {
  const runs = greenRuns().filter((r) => r.name !== "Build oxy");
  const otherApp: CheckRun = { ...ok("Build oxy"), app: { slug: "my-app" } };
  const otherWorkflow: CheckRun = {
    ...ok("Build oxy"),
    workflow: { ...PR_RUN, path: ".github/workflows/x.yaml" }
  };
  const noWorkflow: CheckRun = { ...ok("Build oxy"), workflow: null };
  for (const fake of [otherApp, otherWorkflow, noWorkflow])
    assert.deepEqual(evaluateChecks([...runs, fake], greenStatuses, cfg, true).waiting, [
      "Build oxy (not reported)"
    ]);
  // A reusable workflow's run path carries `@ref`: still ci.yaml.
  const reusable: CheckRun = {
    ...ok("Build oxy"),
    workflow: { ...PR_RUN, path: `${CI}@refs/heads/main` }
  };
  assert.deepEqual(evaluateChecks([...runs, reusable], greenStatuses, cfg, true).waiting, []);
});

test("only the newest pull_request run of ci.yaml judges the head: a dispatch that skipped jobs does not", () => {
  // `workflow_dispatch` with agentic_only=true skips the Rust jobs; newer than the PR's run.
  const dispatch = {
    ...PR_RUN,
    event: "workflow_dispatch",
    suiteId: 2,
    createdAt: "2026-12-03T11:00:00Z"
  };
  const fromDispatch = (r: CheckRun): CheckRun => ({ ...r, workflow: dispatch });
  const prRun = greenRuns().map((r) =>
    r.name === "Build oxy" ? run("Build oxy", "completed", "failure") : r
  );
  const allSkipped = webOnlyRuns().map(fromDispatch);
  // The dispatch's skips cannot paper over the PR run's red Build oxy...
  assert.deepEqual(evaluateChecks([...prRun, ...allSkipped], greenStatuses, cfg, true).red, [
    "Build oxy: failure"
  ]);
  // ...and a head with only a dispatch run has no CI result at all.
  assert.equal(evaluateChecks(allSkipped, greenStatuses, cfg, true).present, 3);
  assert.ok(
    evaluateChecks(allSkipped, greenStatuses, cfg, true).waiting.includes(
      "Build oxy (not reported)"
    )
  );
  // A newer pull_request run on the same head (a re-run, a reopen) supersedes the older one.
  const rerun = { ...PR_RUN, suiteId: 3, createdAt: "2026-12-03T12:00:00Z" };
  const newer = greenRuns().map((r) => ({ ...r, workflow: rerun }));
  assert.deepEqual(evaluateChecks([...prRun, ...newer], greenStatuses, cfg, true).red, []);
});

test("a status from the gate bot counts only when it links to the default branch's review-gate run", () => {
  const only = (run: StatusRun | null) =>
    evaluateChecks(
      greenRuns(),
      [gateStatus("review-gate", "success", run), ...greenStatuses.slice(1)],
      cfg,
      true
    ).waiting;
  const notCounted = ["review-gate (not reported)"];
  assert.deepEqual(
    only({ ...GATE_RUN, path: ".github/workflows/ci.yaml" }),
    notCounted,
    "another workflow"
  );
  assert.deepEqual(only({ ...GATE_RUN, event: "pull_request" }), notCounted, "a PR's own copy");
  assert.deepEqual(
    only({ ...GATE_RUN, headBranch: "feature" }),
    notCounted,
    "not the default branch's copy"
  );
  assert.deepEqual(only(null), notCounted, "no run URL");
  assert.deepEqual(only({ ...GATE_RUN, event: "pull_request_target", headBranch: "feature" }), []);
  assert.deepEqual(only(GATE_RUN), []);
});

test("a capped file listing is never docs-only, and is ejected: high risk cannot be judged", () => {
  const docs = pr({ files: [{ filename: "internal-docs/code-review.md" }], filesComplete: false });
  assert.equal(ciSkipsPr(docs, cfg), false);
  const d = decide(input({ pr: docs, checkRuns: [] }), cfg);
  assert.equal(d.action, "eject");
  assert.match(d.why, /too many files to judge high risk; merge by hand/);
  assert.equal(ciSkipsPr({ ...docs, filesComplete: true }, cfg), true);
});

test("what the train trusts is itself HIGH_RISK, so the review gate needs an owner for it too", () => {
  for (const path of [
    ".github/CODEOWNERS",
    ".github/merge-train.yml",
    ".github/workflows/merge-train.yaml",
    "scripts/review/merge-train.ts",
    "scripts/review/src/train.ts"
  ])
    assert.notEqual(touchedAreas([path], HIGH_RISK).length, 0, path);
});

// --- High-risk approval, re-derived by the train ----------------------------------------

const OWNERS = parseCodeowners(".github/workflows/ @carol\nscripts/review/ @carol\n");
const review = (login: string, state: string, commit_id: string): HeadReview => ({
  state,
  user: { login },
  commit_id
});
const approvalFor = (files: string[], reviews: HeadReview[], author = "alice") =>
  headApproval({ files, reviews, author, headSha: HEAD, rules: OWNERS, highRisk: HIGH_RISK });

test("a PR touching no high-risk path needs no approval", () => {
  assert.equal(approvalFor(["crates/core/src/lib.rs"], []).state, "none");
});

test("a workflow change needs an owner, not the author, approving this exact head", () => {
  const wf = [".github/workflows/ci.yaml"];
  assert.equal(approvalFor(wf, []).state, "missing");
  assert.equal(approvalFor(wf, [review("alice", "APPROVED", HEAD)], "alice").state, "missing");
  assert.equal(
    approvalFor(wf, [review("dave", "APPROVED", HEAD)]).state,
    "missing",
    "not an owner"
  );
  assert.equal(approvalFor(wf, [review("carol", "APPROVED", HEAD)]).state, "approved");
  assert.equal(
    approvalFor(["scripts/review/gate.ts"], [review("carol", "APPROVED", "b".repeat(40))]).state,
    "stale"
  );
  assert.equal(
    approvalFor(wf, [review("carol", "APPROVED", HEAD), review("carol", "CHANGES_REQUESTED", HEAD)])
      .state,
    "missing",
    "the owner's latest review decides"
  );
});

test("the train ejects a missing high-risk approval even when the status says success", () => {
  const d = decide(input({ approval: { state: "missing", why: "Needs an approval: ci" } }), cfg);
  assert.equal(d.action, "eject");
  assert.match(d.why, /high-risk approval: Needs an approval/);
  const stale = decide(
    input({ approval: { state: "stale", why: "an owner's approval of aaaa" } }),
    cfg
  );
  assert.equal(stale.action, "wait");
});

// --- Decisions --------------------------------------------------------------------------

test("green and up to date merges at the exact head sha", () => {
  const d = decide(input(), cfg);
  assert.equal(d.action, "merge");
  assert.equal(d.action === "merge" && d.sha, HEAD);
});

test("green, stale, overlapping refreshes instead of merging", () => {
  const d = decide(input({ delta: behind(["crates/core/src/x.rs"]) }), cfg);
  assert.equal(d.action, "refresh");
  assert.equal(d.action === "refresh" && d.sha, HEAD);
});

test("green, stale, no overlap merges directly", () => {
  assert.equal(decide(input({ delta: behind(["crates/git/src/x.rs"]) }), cfg).action, "merge");
});

test("a pending head that needs a refresh is refreshed now, not after its stale run", () => {
  const runs = greenRuns().map((r) =>
    r.name === "Build oxy" ? { ...r, status: "in_progress", conclusion: null } : r
  );
  assert.equal(
    decide(input({ checkRuns: runs, delta: behind(["Cargo.lock"]) }), cfg).action,
    "refresh"
  );
});

test("green but mergeability still being computed waits rather than merging", () => {
  assert.equal(decide(input({ pr: pr({ mergeableState: "unknown" }) }), cfg).action, "wait");
});

test("a re-run attempt in the PR's suite replaces the earlier attempt of the same name", () => {
  const first = { ...run("Build oxy", "completed", "failure"), id: 10 };
  const rerun = { ...ok("Build oxy"), id: 11 };
  const others = greenRuns().filter((r) => r.name !== "Build oxy");
  assert.deepEqual(evaluateChecks([...others, first, rerun], greenStatuses, cfg, true).red, []);
  assert.deepEqual(
    evaluateChecks([...others, rerun, { ...first, id: 12 }], greenStatuses, cfg, true).red,
    ["Build oxy: failure"]
  );
});

test("ineligible PRs are ejected", () => {
  for (const [o, why] of [
    [{ draft: true }, /draft/],
    [{ fromFork: true }, /fork/],
    [{ baseRef: "release/1.0" }, /targets release\/1.0/],
    [{ mergeableState: "dirty" }, /conflicts/]
  ] as const) {
    const d = decide(input({ pr: pr(o) }), cfg);
    assert.equal(d.action, "eject");
    assert.match(d.why, why);
  }
});

test("a red required check ejects, before any refresh", () => {
  const statuses = greenStatuses.map((s) =>
    s.context === "review-gate" ? { ...s, state: "failure" } : s
  );
  const d = decide(input({ statuses, delta: behind(["Cargo.lock"]) }), cfg);
  assert.equal(d.action, "eject");
  assert.match(d.why, /review-gate: failure/);
});

test("zero required checks waits, then stalls; a stalled head is never merged", () => {
  const early = decide(input({ checkRuns: outageRuns, statuses: [], now: minutesLater(10) }), cfg);
  assert.equal(early.action, "wait");
  const late = decide(input({ checkRuns: outageRuns, statuses: [], now: minutesLater(31) }), cfg);
  assert.equal(late.action, "stall");
  assert.match(late.why, /no required check or status/);
});

test("checks still running past the timeout eject; before it, wait", () => {
  const runs = greenRuns().map((r) =>
    r.name === "Build oxy" ? { ...r, status: "queued", conclusion: null } : r
  );
  assert.equal(decide(input({ checkRuns: runs, now: minutesLater(60) }), cfg).action, "wait");
  const d = decide(input({ checkRuns: runs, now: minutesLater(181) }), cfg);
  assert.equal(d.action, "eject");
  assert.match(d.why, /timed out .* Build oxy/);
});

// --- The queue --------------------------------------------------------------------------

test("only a person's label counts, and the last add sets the place in the queue", () => {
  const events = [
    labeled("alice", "User", "2026-12-03T09:00:00Z"),
    labeled("alice", "User", "2026-12-03T09:30:00Z", "other"),
    labeled("bob", "User", "2026-12-03T10:00:00Z")
  ];
  assert.deepEqual(labeledByPerson(events, "merge-train"), new Date("2026-12-03T10:00:00Z"));
  assert.equal(
    labeledByPerson([labeled("bot", "Bot", "2026-12-03T09:00:00Z")], "merge-train"),
    null
  );
  assert.deepEqual(
    order([
      { number: 9, labeledAt: minutesLater(2) },
      { number: 7, labeledAt: minutesLater(1) },
      { number: 5, labeledAt: minutesLater(2) }
    ]).map((p) => p.number),
    [7, 5, 9]
  );
});

// --- When a PR last left the train --------------------------------------------------------

const BOT = "merge-train[bot]";
const comment = (
  login: string,
  at: string,
  body = `${COMMENT_MARKER}\nMerge train: took it off`
) => ({
  body,
  created_at: at,
  user: { login }
});

test("only the App's own merges and eject comments mark a departure", () => {
  const merges = [
    { merged_at: "2026-12-03T10:00:00Z", merged_by: { login: BOT } },
    { merged_at: "2026-12-03T11:00:00Z", merged_by: { login: "alice" } }
  ];
  const comments = [comment(BOT, "2026-12-03T10:30:00Z")];
  assert.deepEqual(
    lastDeparture({ botLogin: BOT, merges, comments }),
    new Date("2026-12-03T10:30:00Z")
  );
});

test("a spoofed marker comment does not move the clock", () => {
  const comments = [
    comment("mallory", "2026-12-03T12:00:00Z"),
    comment(BOT, "2026-12-03T09:00:00Z")
  ];
  assert.deepEqual(
    lastDeparture({ botLogin: BOT, merges: [], comments }),
    new Date("2026-12-03T09:00:00Z")
  );
  // The App's comment without the marker is not an eject either.
  assert.equal(
    lastDeparture({
      botLogin: BOT,
      merges: [],
      comments: [comment(BOT, "2026-12-03T12:00:00Z", "hello")]
    }),
    null
  );
});

test("a labelled PR closed without merging is not a departure", () => {
  const merges = [{ merged_at: null, merged_by: null }];
  assert.equal(lastDeparture({ botLogin: BOT, merges, comments: [] }), null);
});

// --- The candidate ----------------------------------------------------------------------

const sha = (c: string) => c.repeat(40);
const gitCommit = (s: string, parents: string[], message: string): GitCommit => ({
  sha: s,
  tree: `tree-${s.slice(0, 4)}`,
  parents,
  message,
  date: "2026-12-03T10:00:00Z"
});

test("the candidate is read back from its merge commits, base first, and only those", () => {
  const [base, h1, h2, m1, m2] = [sha("0"), sha("1"), sha("2"), sha("5"), sha("6")];
  const c = parseCandidate([
    gitCommit(m2, [m1, h2], memberMessage(12, h2)),
    gitCommit(m1, [base, h1], memberMessage(11, h1)),
    gitCommit(base, [sha("9")], "fix: something on main")
  ]);
  assert.equal(c?.base, base);
  assert.equal(c?.sha, m2);
  assert.deepEqual(
    c?.members.map((m) => [m.number, m.headSha, m.sha]),
    [
      [11, h1, m1],
      [12, h2, m2]
    ]
  );
  // A message that names a head the commit did not merge is not a member.
  const forged = parseCandidate([
    gitCommit(m1, [base, sha("7")], memberMessage(11, h1)),
    gitCommit(base, [sha("9")], "x")
  ]);
  assert.equal(forged, null);
  assert.equal(parseCandidate([gitCommit(base, [sha("9")], "x")]), null);
});

test("a PR that changes an unlisted workflow file, or only docs, does not ride a candidate", () => {
  assert.equal(canRide(pr(), cfg), true);
  assert.equal(canRide(pr({ files: [{ filename: ".github/workflows/ci.yaml" }] }), cfg), false);
  const listed = ".github/workflows/mobile.yaml";
  assert.ok(cfg.candidateWorkflows.includes(listed));
  assert.equal(
    canRide(pr({ files: [{ filename: listed }, { filename: "mobile/app.ts" }] }), cfg),
    true,
    "a workflow candidate_workflows lists rides"
  );
  assert.equal(
    canRide(pr({ files: [{ filename: listed }, { filename: ".github/workflows/ci.yaml" }] }), cfg),
    false,
    "one unlisted workflow file is enough to stay off"
  );
  assert.equal(
    canRide(
      pr({ files: [{ filename: "x.yaml", previous_filename: ".github/workflows/old.yaml" }] }),
      cfg
    ),
    false,
    "a rename out of .github/workflows still changes one"
  );
  assert.equal(canRide(pr({ files: [{ filename: "docs/a.md" }] }), cfg), false);
});

const rider = (n: number, files = ["crates/core/src/lib.rs"]): Rider => ({
  number: n,
  headSha: sha(String(n)),
  files: files.map((filename) => ({ filename }))
});
const MAIN = sha("0");
const candidateOf = (riders: Rider[], base = MAIN): Candidate => ({
  sha: sha("c"),
  base,
  members: riders.map((r) => ({ number: r.number, headSha: r.headSha, sha: sha("d"), tree: "t" })),
  builtAt: new Date("2026-12-03T10:00:00Z")
});
const plan = (o: Partial<Parameters<typeof planCandidate>[0]>) =>
  planCandidate(
    {
      riders: [rider(1), rider(2)],
      candidate: null,
      mainSha: MAIN,
      mainDelta: null,
      checkRuns: [],
      now: minutesLater(20),
      ...o
    },
    cfg
  );
const green = () => greenRuns().map(candidateRun);

test("no candidate, or one that is not the queue's next green PRs, is built", () => {
  const five = [1, 2, 3, 4, 5].map((n) => rider(n));
  const p = plan({ riders: five });
  assert.equal(p.action, "build");
  assert.deepEqual(
    p.action === "build" && p.riders.map((r) => r.number),
    [1, 2, 3, 4],
    "batch_max PRs"
  );
  const moved = { ...rider(1), headSha: sha("e") };
  assert.equal(plan({ candidate: candidateOf([moved]) }).action, "build", "a pushed head");
  assert.equal(plan({ candidate: candidateOf([rider(2)]) }).action, "build", "out of order");
  // A candidate of the first PRs only (a half, or built before more were labelled) stands.
  assert.equal(plan({ candidate: candidateOf([rider(1)]), checkRuns: green() }).action, "land");
});

test("only ci.yaml's push run on the candidate branch counts as the candidate's CI", () => {
  const c = candidateOf([rider(1), rider(2)]);
  const landed = plan({ candidate: c, checkRuns: green() });
  assert.equal(landed.action, "land");
  assert.equal(landed.action === "land" && landed.exact, true);
  const elsewhere = greenRuns().map((r) => {
    const x = candidateRun(r);
    return { ...x, workflow: x.workflow ? { ...x.workflow, headBranch: "main" } : null };
  });
  assert.equal(plan({ candidate: c, checkRuns: elsewhere }).action, "wait");
  assert.equal(plan({ candidate: c, checkRuns: greenRuns() }).action, "wait", "a PR run");
});

test("a red candidate is halved down to one PR, which is ejected", () => {
  const red = greenRuns().map((r) =>
    candidateRun(r.name === "Build oxy" ? { ...r, conclusion: "failure" } : r)
  );
  const four = [1, 2, 3, 4].map((n) => rider(n));
  const halved = plan({ riders: four, candidate: candidateOf(four), checkRuns: red });
  assert.equal(halved.action, "build");
  assert.deepEqual(halved.action === "build" && halved.riders.map((r) => r.number), [1, 2]);
  assert.match(halved.why, /CI failed on candidate .* Build oxy: failure/);
  const three = plan({ riders: four, candidate: candidateOf(four.slice(0, 3)), checkRuns: red });
  assert.deepEqual(three.action === "build" && three.riders.map((r) => r.number), [1, 2]);
  const one = plan({ riders: four, candidate: candidateOf([rider(1)]), checkRuns: red });
  assert.deepEqual(one.action === "eject" && one.number, 1);
});

test("main moving under the candidate: no shared crate lands on it, a shared one rebuilds", () => {
  const c = candidateOf([rider(1)], sha("f"));
  const apart = plan({
    riders: [rider(1)],
    candidate: c,
    mainDelta: behind(["crates/git/src/a.rs", "web-app/a.tsx"]),
    checkRuns: green()
  });
  assert.equal(apart.action, "land");
  assert.equal(
    apart.action === "land" && apart.exact,
    false,
    "the landed tree is not the tested one"
  );
  for (const files of [["crates/core/src/b.rs"], ["Cargo.lock"]]) {
    const p = plan({
      riders: [rider(1)],
      candidate: c,
      mainDelta: behind(files),
      checkRuns: green()
    });
    assert.equal(p.action, "build", files.join());
    assert.match(p.why, /main moved under the candidate/);
  }
});

test("no CI on the candidate builds it again, ejecting nobody; unfinished past the timeout is narrowed", () => {
  const c = candidateOf([rider(1)]);
  assert.equal(plan({ riders: [rider(1)], candidate: c, now: minutesLater(5) }).action, "wait");
  const again = plan({ riders: [rider(1), rider(2)], candidate: c, now: minutesLater(45) });
  assert.equal(again.action, "build", "a lost push gets another one");
  assert.deepEqual(
    again.action === "build" && again.riders.map((r) => r.number),
    [1],
    "the same PRs"
  );
  assert.match(again.why, /no CI run on candidate .* building it again/);
  const running = greenRuns().map((r) =>
    candidateRun(r.name === "Build oxy" ? { ...r, status: "in_progress", conclusion: null } : r)
  );
  const before = { riders: [rider(1)], candidate: c, checkRuns: running };
  assert.equal(plan({ ...before, now: minutesLater(60) }).action, "wait");
  // One PR alone past the timeout is ejected, and the tick stops: never rebuilt forever.
  const alone = plan({ ...before, now: minutesLater(400) });
  assert.equal(alone.action, "eject");
  assert.equal(alone.action === "eject" && alone.halt, true);
  assert.match(alone.why, /timed out: CI on candidate .* Build oxy/);
  // Several past the timeout: the first half is tested again, as for a red candidate.
  const four = [1, 2, 3, 4].map((n) => rider(n));
  const late = plan({
    riders: four,
    candidate: candidateOf(four),
    checkRuns: running,
    now: minutesLater(400)
  });
  assert.deepEqual(late.action === "build" && late.riders.map((r) => r.number), [1, 2]);
  // A red candidate of one is ejected without stopping the tick.
  const red = greenRuns().map((r) =>
    candidateRun(r.name === "Build oxy" ? { ...r, conclusion: "failure" } : r)
  );
  const redOne = plan({ riders: [rider(1)], candidate: c, checkRuns: red });
  assert.equal(redOne.action === "eject" && redOne.halt, false);
});

test("the squash body keeps the commit messages and co-authors, with the trailer last", () => {
  const c = (message: string, login: string | null, name = "N", email = "n@x"): PrCommit => ({
    message,
    authorName: name,
    authorEmail: email,
    login
  });
  const body = squashBody(
    [
      c("feat: one\n\nWhy.", "alice", "Alice", "a@x"),
      c("chore: bump\n\nCo-authored-by: Bot <bot@x>", "bot", "Bot", "bot@x"),
      c("fix: two", "carol", "Carol", "c@x"),
      c("fix: three", "carol", "Carol", "c@x")
    ],
    "alice",
    sha("d")
  );
  assert.equal(
    body,
    `* feat: one\n\nWhy.\n\n* chore: bump\n\nCo-authored-by: Bot <bot@x>\n\n* fix: two\n\n* fix: three\n\nCo-authored-by: Carol <c@x>\n\n${testedTrailer(sha("d"))}`,
    "the PR's author is not a co-author, one already credited is not added twice"
  );
  assert.equal(body.split("\n").at(-1), testedTrailer(sha("d")), "ci.yaml reads the last match");
  assert.equal(squashBody([], "alice", sha("d")), testedTrailer(sha("d")));
});

test("the tested trailer names the candidate commit in the form ci.yaml reads", () => {
  assert.equal(testedTrailer(sha("d")), `${TESTED_TRAILER}: ${sha("d")}`);
  assert.match(testedTrailer(sha("d")), /^Merge-Train-Tested: [0-9a-f]{40}$/);
});
