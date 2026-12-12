import assert from "node:assert/strict";
import { test } from "node:test";
import type { Candidate, GitCommit, PrCommit, Rider } from "./train.ts";
import {
  canRide,
  memberMessage,
  parseCandidate,
  planCandidate,
  squashBody,
  TESTED_TRAILER,
  testedTrailer
} from "./train.ts";
import { behind, candidateRun, cfg, greenRuns, minutesLater, pr } from "./train-fixtures.ts";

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
    mainDelta: behind(["crates/infrastructure/git/src/a.rs", "web-app/a.tsx"]),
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
