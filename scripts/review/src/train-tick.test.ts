import assert from "node:assert/strict";
import { test } from "node:test";
import { memberMessage, testedTrailer } from "./train.ts";
import {
  behind,
  candidateRun,
  cfg,
  greenRuns,
  minutesLater,
  outageRuns,
  upToDate
} from "./train-fixtures.ts";
import type { TrainReader, TrainWriter } from "./train-tick.ts";
import { isDryRun, tick, WriteError, writerFor } from "./train-tick.ts";
import type { Call, World } from "./train-tick-fixtures.ts";
import {
  approvedReader,
  BASE,
  commit,
  details,
  fakeReader,
  greenCandidate,
  landing,
  names,
  recordingWriter,
  staleQueue,
  throwingWriter,
  WORKFLOW_CHANGE,
  withCandidate
} from "./train-tick-fixtures.ts";

// --- The tick ---------------------------------------------------------------------------

const world = (): World => ({
  prs: new Map([
    [1, { details: details(1), runs: greenRuns(), delta: upToDate }],
    [2, { details: details(2), runs: greenRuns(), delta: behind(["crates/core/x.rs"]) }],
    [3, { details: details(3, { draft: true }), runs: [], delta: upToDate }]
  ]),
  mainShas: ["m1"],
  merged: new Set()
});

test("a tick merges the head, puts the stale next one on a candidate, and stops there", async () => {
  const calls: Call[] = [];
  const lines: string[] = [];
  await tick(fakeReader(world()), recordingWriter(calls), cfg, {
    now: minutesLater(5),
    log: (l) => lines.push(l)
  });
  const sha2 = details(2).headSha;
  assert.deepEqual(calls.slice(0, 3), [
    ["merge", 1, details(1).headSha, "squash"],
    ["setBranch", cfg.candidateBranch, "m1"],
    ["mergeInto", cfg.candidateBranch, sha2, memberMessage(2, sha2)]
  ]);
  assert.equal(calls.length, 3, "the PR's own branch is never updated");
  assert.match(lines.join("\n"), /Queue: #1, #2, #3/);
});

test("a dry run makes no write call at all, whatever the queue holds", async () => {
  const w = world();
  w.prs.set(4, { details: details(4, { mergeableState: "dirty" }), runs: [], delta: upToDate });
  const lines: string[] = [];
  const log = (l: string) => lines.push(l);
  for (const [live, env] of [
    [false, {}],
    [true, { MERGE_TRAIN_DRY_RUN: "1" }]
  ] as const) {
    const dry = isDryRun(live, env);
    assert.equal(dry, true);
    await tick(fakeReader(w), writerFor(dry, throwingWriter, log), cfg, {
      now: minutesLater(5),
      log
    });
  }
  assert.equal(isDryRun(true, {}), false, "only --live without the override writes");
  assert.match(lines.join("\n"), /would merge #1 by squash/);
  assert.match(lines.join("\n"), /would merge 2{40} into merge-train\/candidate$/m);
});

test("main moving under the merge (405 base branch was modified) re-ticks, never ejects", async () => {
  const calls: Call[] = [];
  const race = new WriteError(
    "Base branch was modified. Review and try the merge again. (HTTP 405)",
    405
  );
  await tick(fakeReader(world()), recordingWriter(calls, { merge: race }), cfg, {
    now: minutesLater(5),
    log: () => {}
  });
  assert.deepEqual(
    calls.map((c) => c[0]),
    ["merge"]
  );
  // Any other 405 (not mergeable) is a reason to take the PR off.
  const calls2: Call[] = [];
  const refused = new WriteError("Pull Request is not mergeable (HTTP 405)", 405);
  await tick(fakeReader(world()), recordingWriter(calls2, { merge: refused }), cfg, {
    now: minutesLater(5),
    log: () => {},
    maxPrs: 1
  });
  assert.deepEqual(
    calls2.map((c) => c[0]),
    ["merge", "removeLabel", "comment"]
  );
});

test("the sha race: a head that moved before the merge is re-read next tick, not ejected", async () => {
  const calls: Call[] = [];
  const race = new WriteError(
    "Head branch was modified. Review and try the merge again. (HTTP 409)",
    409
  );
  await tick(fakeReader(world()), recordingWriter(calls, { merge: race }), cfg, {
    now: minutesLater(5),
    log: () => {}
  });
  assert.deepEqual(
    calls.map((c) => c[0]),
    ["merge"],
    "no eject, no next PR"
  );
});

test("main moving between the read and the merge re-decides before merging", async () => {
  const w = world();
  w.mainShas = ["m1", "m2", "m2"];
  const lines: string[] = [];
  const calls: Call[] = [];
  await tick(fakeReader(w), recordingWriter(calls), cfg, {
    now: minutesLater(5),
    log: (l) => lines.push(l),
    maxPrs: 1
  });
  assert.match(lines.join("\n"), /main moved since the read; deciding again/);
  assert.deepEqual(calls[0], ["merge", 1, details(1).headSha, "squash"]);
});

test("a lost merge answer is checked against the PR before anything else", async () => {
  const w = world();
  w.merged.add(1);
  const calls: Call[] = [];
  await tick(
    fakeReader(w),
    recordingWriter(calls, { merge: new WriteError("empty body", null) }),
    cfg,
    {
      now: minutesLater(5),
      log: () => {},
      maxPrs: 2
    }
  );
  assert.deepEqual(
    names(calls),
    ["merge", "setBranch", "mergeInto"],
    "PR 1 counted merged, PR 2 next"
  );
});

test("a conflict on update ejects: label off first, then one comment, then the next PR", async () => {
  const w = world();
  w.prs.delete(1);
  const p2 = w.prs.get(2);
  if (p2) p2.files = WORKFLOW_CHANGE;
  const calls: Call[] = [];
  const conflict = new WriteError("merge conflict between base and head (HTTP 422)", 422);
  await tick(approvedReader(w), recordingWriter(calls, { updateBranch: conflict }), cfg, {
    now: minutesLater(5),
    log: () => {}
  });
  assert.deepEqual(
    calls.map((c) => c[0]),
    ["updateBranch", "removeLabel", "comment", "removeLabel", "comment"]
  );
  assert.match(String(calls[2]?.[2]), /merge conflict/);
  assert.match(String(calls[4]?.[2]), /draft/);
});

test("a stall ejects the head and stops the tick: an outage is not the next PR's fault", async () => {
  const w = world();
  w.prs.set(1, { details: details(1), runs: outageRuns, delta: upToDate });
  const calls: Call[] = [];
  const statusless: TrainReader = { ...fakeReader(w), statuses: async () => [] };
  await tick(statusless, recordingWriter(calls), cfg, { now: minutesLater(45), log: () => {} });
  assert.deepEqual(
    calls.map((c) => c[0]),
    ["removeLabel", "comment"]
  );
  assert.match(String(calls[1]?.[2]), /stalled/);
});

test("a timeout ejects the head and stops the tick: an outage holding every PR empties no queue", async () => {
  const w = world();
  const queued = greenRuns().map((r) =>
    r.name === "Build oxy" ? { ...r, status: "queued", conclusion: null } : r
  );
  w.prs.set(1, { details: details(1), runs: queued, delta: upToDate });
  w.prs.set(2, { details: details(2), runs: queued, delta: upToDate });
  const calls: Call[] = [];
  await tick(fakeReader(w), recordingWriter(calls), cfg, { now: minutesLater(400), log: () => {} });
  assert.deepEqual(
    calls.map((c) => [c[0], c[1]]),
    [
      ["removeLabel", 1],
      ["comment", 1]
    ]
  );
  assert.match(String(calls[1]?.[2]), /timed out/);
});

test("the clocks start when a PR reached the front, not at its label", async () => {
  // Labelled at T0+1m, still waiting at T0+400m: past the timeout from the label, but the
  // PR ahead of it left at T0+300m, so it has been at the front for 100 minutes only.
  const w = world();
  const queued = greenRuns().map((r) =>
    r.name === "Build oxy" ? { ...r, status: "queued", conclusion: null } : r
  );
  w.prs = new Map([[1, { details: details(1), runs: queued, delta: upToDate }]]);
  w.departed = minutesLater(300);
  const lines: string[] = [];
  const calls: Call[] = [];
  await tick(fakeReader(w), recordingWriter(calls), cfg, {
    now: minutesLater(400),
    log: (l) => lines.push(l)
  });
  assert.deepEqual(calls, []);
  assert.match(lines.join("\n"), /wait: waiting for Build oxy/);
  // With nobody ahead of it recently, the same PR times out.
  w.departed = minutesLater(-100);
  await tick(fakeReader(w), recordingWriter(calls), cfg, { now: minutesLater(400), log: () => {} });
  assert.deepEqual(
    calls.map((c) => c[0]),
    ["removeLabel", "comment"]
  );
});

// --- The candidate ----------------------------------------------------------------------

test("stale green PRs ride one candidate together, up to batch_max", async () => {
  const w = staleQueue();
  const calls: Call[] = [];
  await tick(fakeReader(w), recordingWriter(calls), cfg, { now: minutesLater(5), log: () => {} });
  assert.deepEqual(names(calls), ["setBranch", "mergeInto", "mergeInto", "mergeInto"]);
  assert.deepEqual(
    calls.filter((c) => c[0] === "mergeInto").map((c) => c[2]),
    [1, 2, 3].map((n) => details(n).headSha),
    "in queue order"
  );
});

test("a PR still running its own CI is not put on a candidate, and stops the batch behind it", async () => {
  const w = staleQueue();
  const pending = greenRuns().map((r) =>
    r.name === "Build oxy" ? { ...r, status: "in_progress", conclusion: null } : r
  );
  const p2 = w.prs.get(2);
  if (p2) p2.runs = pending;
  const calls: Call[] = [];
  await tick(fakeReader(w), recordingWriter(calls), cfg, { now: minutesLater(5), log: () => {} });
  assert.deepEqual(names(calls), ["setBranch", "mergeInto"], "#1 alone");
  const head = staleQueue();
  const p1 = head.prs.get(1);
  if (p1) p1.runs = pending;
  const calls2: Call[] = [];
  await tick(fakeReader(head), recordingWriter(calls2), cfg, {
    now: minutesLater(5),
    log: () => {}
  });
  assert.deepEqual(calls2, [], "the head waits for its own CI first");
});

test("a green candidate lands its PRs in order by squash, each leaving main at the tested tree", async () => {
  const w = staleQueue();
  withCandidate(w, [1, 2], greenCandidate());
  // After #1 lands main is M1 with the candidate's tree at #1; after #2, M2 likewise.
  w.commits?.set("M1", commit("M1", [BASE], "#1", "t-after-1"));
  w.commits?.set("M2", commit("M2", ["M1"], "#2", "t-after-2"));
  const calls: Call[] = [];
  const lines: string[] = [];
  const { reader, writer } = landing(w, calls);
  await tick(reader, writer, cfg, {
    now: minutesLater(20),
    log: (l) => lines.push(l)
  });
  // Each squash keeps the default body (commit messages, the other author credited) and
  // ends with the candidate commit that has its tree, so main's CI can skip that tree.
  assert.deepEqual(
    calls.map((c) => c.slice(0, 4)),
    [
      ["merge", 1, details(1).headSha, "squash"],
      ["merge", 2, details(2).headSha, "squash"]
    ]
  );
  assert.equal(
    calls[0]?.[4],
    `* feat: PR 1\n\nWhy it changes.\n\n* fix: review\n\nCo-authored-by: Bob <bob@example.com>\n\n${testedTrailer("m1".padEnd(40, "0"))}`
  );
  assert.match(String(calls[1]?.[4]), new RegExp(`\\n${testedTrailer("m2".padEnd(40, "0"))}$`));
  assert.doesNotMatch(lines.join("\n"), /::error::/);
});

test("a candidate landed on a main that moved carries no tested trailer: main's CI runs", async () => {
  const w = staleQueue();
  const older = "o".repeat(40);
  w.commits?.set(older, commit(older, ["p".repeat(40)], "feat: an older main"));
  withCandidate(w, [1], greenCandidate(), older);
  w.commits?.set("M1", commit("M1", [BASE], "#1", "t-whatever"));
  const moved = { behindBy: 1, files: [{ filename: "web-app/a.tsx" }], complete: true };
  const reader0 = fakeReader(w);
  const calls: Call[] = [];
  const { reader, writer } = landing(w, calls);
  await tick(
    { ...reader, compare: async (a, b) => (a === older ? moved : reader0.compare(a, b)) },
    writer,
    cfg,
    {
      now: minutesLater(20),
      log: () => {},
      maxPrs: 1
    }
  );
  assert.deepEqual(calls, [["merge", 1, details(1).headSha, "squash"]]);
});

test("a candidate with no CI run past the stall time is built again, and nobody is ejected", async () => {
  const w = staleQueue();
  withCandidate(w, [1, 2], []);
  const calls: Call[] = [];
  await tick(fakeReader(w), recordingWriter(calls), cfg, { now: minutesLater(45), log: () => {} });
  assert.deepEqual(names(calls), ["setBranch", "mergeInto", "mergeInto"]);
  assert.deepEqual(
    calls.filter((c) => c[0] === "mergeInto").map((c) => c[2]),
    [details(1).headSha, details(2).headSha],
    "the same PRs, not #3 behind them"
  );
});

test("a candidate of one still unfinished past the timeout ejects it and stops the tick", async () => {
  const w = staleQueue();
  withCandidate(
    w,
    [1],
    greenRuns().map((r) =>
      candidateRun(r.name === "Build oxy" ? { ...r, status: "in_progress", conclusion: null } : r)
    )
  );
  const calls: Call[] = [];
  await tick(fakeReader(w), recordingWriter(calls), cfg, { now: minutesLater(400), log: () => {} });
  assert.deepEqual(names(calls), ["removeLabel", "comment"], "#2 and #3 are not touched");
  assert.match(String(calls[1]?.[2]), /timed out/);
});

test("a squash that leaves main at another tree than the one tested stops the train", async () => {
  const w = staleQueue();
  withCandidate(w, [1, 2], greenCandidate());
  w.commits?.set("M1", commit("M1", [BASE], "#1", "t-something-else"));
  const calls: Call[] = [];
  const lines: string[] = [];
  const { reader, writer } = landing(w, calls);
  await tick(reader, writer, cfg, {
    now: minutesLater(20),
    log: (l) => lines.push(l)
  });
  assert.deepEqual(names(calls), ["merge"], "#2 is not merged");
  assert.match(lines.join("\n"), /::error::#1 landed .* not the tree CI tested/);
});

test("a red candidate of several is halved; a red candidate of one ejects that PR", async () => {
  const red = greenRuns().map((r) =>
    candidateRun(r.name === "Build oxy" ? { ...r, conclusion: "failure" } : r)
  );
  const w = staleQueue();
  withCandidate(w, [1, 2, 3], red);
  const calls: Call[] = [];
  await tick(fakeReader(w), recordingWriter(calls), cfg, { now: minutesLater(20), log: () => {} });
  assert.deepEqual(names(calls), ["setBranch", "mergeInto", "mergeInto"]);
  assert.deepEqual(
    calls.filter((c) => c[0] === "mergeInto").map((c) => c[2]),
    [details(1).headSha, details(2).headSha],
    "the first half: #1 and #2"
  );

  const one = staleQueue();
  withCandidate(one, [1], red);
  const calls2: Call[] = [];
  await tick(fakeReader(one), recordingWriter(calls2), cfg, {
    now: minutesLater(20),
    log: () => {},
    maxPrs: 1
  });
  assert.deepEqual(names(calls2), ["removeLabel", "comment"]);
  assert.match(String(calls2[1]?.[2]), /CI failed on main merged with it/);
});

test("a candidate still running is waited for; the PRs' own branches are never touched", async () => {
  const w = staleQueue();
  withCandidate(
    w,
    [1, 2, 3],
    greenRuns().map((r) =>
      candidateRun(r.name === "Build oxy" ? { ...r, status: "in_progress", conclusion: null } : r)
    )
  );
  const calls: Call[] = [];
  await tick(fakeReader(w), recordingWriter(calls), cfg, { now: minutesLater(20), log: () => {} });
  assert.deepEqual(calls, []);
});

test("a conflict between a PR and main on the candidate ejects it; one with a PR ahead waits", async () => {
  const w = staleQueue();
  const conflict = new WriteError("Merge conflict (HTTP 409)", 409);
  const calls: Call[] = [];
  await tick(fakeReader(w), recordingWriter(calls, { mergeInto: conflict }), cfg, {
    now: minutesLater(5),
    log: () => {},
    maxPrs: 1
  });
  assert.deepEqual(names(calls), ["setBranch", "mergeInto", "removeLabel", "comment"]);
  assert.match(String(calls[3]?.[2]), /merge conflict/);

  // #2 conflicts only with #1, ahead of it: #1 is tested alone, #2 keeps its label.
  const w2 = staleQueue();
  const calls2: Call[] = [];
  let merges = 0;
  const writer = recordingWriter(calls2);
  const conflictOnSecond: TrainWriter = {
    ...writer,
    mergeInto: async (...a) => {
      merges += 1;
      if (merges === 2) {
        calls2.push(["mergeInto", ...a]);
        throw conflict;
      }
      return writer.mergeInto(...a);
    }
  };
  await tick(fakeReader(w2), conflictOnSecond, cfg, { now: minutesLater(5), log: () => {} });
  assert.deepEqual(names(calls2), ["setBranch", "mergeInto", "mergeInto"]);
});

test("the candidate is built in place: reset to main, then each PR merged onto it", async () => {
  // ci.yaml's push trigger has paths-ignore, so a ref moved to a commit already pushed
  // (the old build on a scratch branch) starts no run; each merge here is a new commit.
  const w = staleQueue();
  const calls: Call[] = [];
  await tick(fakeReader(w), recordingWriter(calls), cfg, { now: minutesLater(5), log: () => {} });
  assert.deepEqual(calls[0], ["setBranch", cfg.candidateBranch, BASE], "reset to main first");
  for (const c of calls) assert.equal(c[1], cfg.candidateBranch, `${c[0]} names another branch`);
  assert.equal(names(calls).lastIndexOf("setBranch"), 0, "never moved after the merges");
});

test("only the candidate tip's CI counts: a green run on an earlier member's commit lands nothing", async () => {
  const w = staleQueue();
  const tip = withCandidate(w, [1, 2], []);
  const first = "m1".padEnd(40, "0");
  assert.notEqual(tip, first);
  w.runsOn?.set(first, greenCandidate());
  const calls: Call[] = [];
  const lines: string[] = [];
  await tick(fakeReader(w), recordingWriter(calls), cfg, {
    now: minutesLater(20),
    log: (l) => lines.push(l)
  });
  assert.deepEqual(calls, [], "waits for the tip's own run");
  assert.match(lines.join("\n"), /has not reported yet/);

  // A red tip is red, whatever the earlier commit's run said: halved, not landed.
  w.runsOn?.set(
    tip,
    greenRuns().map((r) =>
      candidateRun(r.name === "Build oxy" ? { ...r, conclusion: "failure" } : r)
    )
  );
  const calls2: Call[] = [];
  await tick(fakeReader(w), recordingWriter(calls2), cfg, { now: minutesLater(20), log: () => {} });
  assert.deepEqual(names(calls2), ["setBranch", "mergeInto"], "#1 alone, the first half");
});

test("a build that stops early is a shorter candidate, and lands only the PRs it holds", async () => {
  // #2 conflicted with #1 while building: the candidate is main + #1, its tip a new commit.
  const w = staleQueue();
  withCandidate(w, [1], greenCandidate());
  w.commits?.set("M1", commit("M1", [BASE], "#1", "t-after-1"));
  const calls: Call[] = [];
  const { reader, writer } = landing(w, calls);
  await tick(reader, writer, cfg, { now: minutesLater(20), log: () => {} });
  assert.deepEqual(
    calls.filter((c) => c[0] === "merge").map((c) => c[1]),
    [1],
    "#2 was never on the candidate, so it does not land from it"
  );
});

test("a cancelled run on the candidate tip is red: a batch is halved, never landed", async () => {
  // Each member's merge is a push, and ci.yaml cancels the branch's older run; GitHub does
  // not order a concurrency group, so the tip's own run can lose. Halving is bounded.
  const cancelled = greenRuns().map((r) =>
    candidateRun(r.name === "Build oxy" ? { ...r, conclusion: "cancelled" } : r)
  );
  const w = staleQueue();
  withCandidate(w, [1, 2], cancelled);
  const calls: Call[] = [];
  await tick(fakeReader(w), recordingWriter(calls), cfg, { now: minutesLater(20), log: () => {} });
  assert.deepEqual(names(calls), ["setBranch", "mergeInto"], "#1 alone, the first half");
});

test("GitHub refusing the App the candidate branch falls back to update-branch on the PR", async () => {
  const w = staleQueue();
  const refused = new WriteError("Resource not accessible by integration (HTTP 403)", 403);
  const calls: Call[] = [];
  await tick(fakeReader(w), recordingWriter(calls, { setBranch: refused }), cfg, {
    now: minutesLater(5),
    log: () => {}
  });
  assert.deepEqual(names(calls), ["setBranch", "updateBranch"]);
});

test("the departure read reaches back to the oldest label in the queue", async () => {
  const w = world();
  await tick(fakeReader(w), recordingWriter([]), cfg, { now: minutesLater(5), log: () => {} });
  // fakeReader labels PR n at T0+n minutes: PR 1 is the oldest.
  assert.deepEqual(w.departureSince, minutesLater(1));
});
