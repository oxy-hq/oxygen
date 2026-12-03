import assert from "node:assert/strict";
import { test } from "node:test";
import type { CheckRun, MainDelta } from "./train.ts";
import {
  behind,
  cfg,
  greenRuns,
  greenStatuses,
  labeled,
  minutesLater,
  outageRuns,
  T0,
  upToDate
} from "./train-fixtures.ts";
import type { PrDetails, TrainReader, TrainWriter } from "./train-tick.ts";
import { isDryRun, tick, WriteError, writerFor } from "./train-tick.ts";

// --- The tick ---------------------------------------------------------------------------

interface World {
  prs: Map<number, { details: PrDetails; runs: CheckRun[]; delta: MainDelta }>;
  mainShas: string[];
  merged: Set<number>;
  departed?: Date;
  departureSince?: Date;
}

function fakeReader(w: World): TrainReader {
  const get = (n: number) => {
    const p = w.prs.get(n);
    if (!p) throw new Error(`no PR ${n}`);
    return p;
  };
  return {
    labeledPrs: async () => [...w.prs.keys()],
    labelEvents: async (n) => [labeled("alice", "User", minutesLater(n).toISOString())],
    pr: async (n) => get(n).details,
    prFiles: async () => [{ filename: "crates/core/src/lib.rs" }],
    mainSha: async () =>
      w.mainShas.length > 1 ? (w.mainShas.shift() ?? "m") : (w.mainShas[0] ?? "m"),
    compare: async (sha) =>
      [...w.prs.values()].find((p) => p.details.headSha === sha)?.delta ?? upToDate,
    checkRuns: async (sha) =>
      [...w.prs.values()].find((p) => p.details.headSha === sha)?.runs ?? [],
    statuses: async () => greenStatuses,
    isMerged: async (n) => w.merged.has(n),
    lastDeparture: async (_label, since) => {
      w.departureSince = since;
      return w.departed ?? null;
    },
    reviews: async () => [],
    codeowners: async () => ""
  };
}

const details = (n: number, o: Partial<PrDetails> = {}): PrDetails => ({
  number: n,
  title: `PR ${n}`,
  author: "alice",
  draft: false,
  fromFork: false,
  baseRef: "main",
  defaultBranch: "main",
  headSha: `${n}`.repeat(40).slice(0, 40),
  mergeableState: "clean",
  changedFiles: 1,
  headCommittedAt: T0,
  ...o
});

type Call = [string, ...unknown[]];

function recordingWriter(
  calls: Call[],
  fail: Partial<Record<keyof TrainWriter, WriteError>> = {}
): TrainWriter {
  const rec =
    (name: keyof TrainWriter) =>
    async (...a: unknown[]) => {
      calls.push([name, ...a]);
      const f = fail[name];
      if (f) throw f;
    };
  return {
    updateBranch: rec("updateBranch"),
    merge: rec("merge"),
    removeLabel: rec("removeLabel"),
    comment: rec("comment")
  };
}

const throwingWriter: TrainWriter = {
  updateBranch: async () => assert.fail("dry run wrote: updateBranch"),
  merge: async () => assert.fail("dry run wrote: merge"),
  removeLabel: async () => assert.fail("dry run wrote: removeLabel"),
  comment: async () => assert.fail("dry run wrote: comment")
};

const world = (): World => ({
  prs: new Map([
    [1, { details: details(1), runs: greenRuns(), delta: upToDate }],
    [2, { details: details(2), runs: greenRuns(), delta: behind(["crates/core/x.rs"]) }],
    [3, { details: details(3, { draft: true }), runs: [], delta: upToDate }]
  ]),
  mainShas: ["m1"],
  merged: new Set()
});

test("a tick merges the head, refreshes the next, and stops there", async () => {
  const calls: Call[] = [];
  const lines: string[] = [];
  await tick(fakeReader(world()), recordingWriter(calls), cfg, {
    now: minutesLater(5),
    log: (l) => lines.push(l)
  });
  assert.deepEqual(calls, [
    ["merge", 1, details(1).headSha, "squash"],
    ["updateBranch", 2, details(2).headSha]
  ]);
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
  assert.match(lines.join("\n"), /would update-branch #2/);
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
    calls.map((c) => c[0]),
    ["merge", "updateBranch"],
    "PR 1 counted merged, PR 2 next"
  );
});

test("a conflict on update ejects: label off first, then one comment, then the next PR", async () => {
  const w = world();
  w.prs.delete(1);
  const calls: Call[] = [];
  const conflict = new WriteError("merge conflict between base and head (HTTP 422)", 422);
  await tick(fakeReader(w), recordingWriter(calls, { updateBranch: conflict }), cfg, {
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

test("the departure read reaches back to the oldest label in the queue", async () => {
  const w = world();
  await tick(fakeReader(w), recordingWriter([]), cfg, { now: minutesLater(5), log: () => {} });
  // fakeReader labels PR n at T0+n minutes: PR 1 is the oldest.
  assert.deepEqual(w.departureSince, minutesLater(1));
});
