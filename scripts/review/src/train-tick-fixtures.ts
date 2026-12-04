// The tick's world for its self-tests (train-tick.test.ts): a reader over fixtures, a
// writer that records each call, and a candidate built from member merge commits.

import assert from "node:assert/strict";
import type { CheckRun, FileChange, GitCommit, MainDelta } from "./train.ts";
import { memberMessage } from "./train.ts";
import {
  behind,
  candidateRun,
  cfg,
  greenRuns,
  greenStatuses,
  labeled,
  minutesLater,
  T0,
  upToDate
} from "./train-fixtures.ts";
import type { PrDetails, TrainReader, TrainWriter, WriteError } from "./train-tick.ts";

export interface World {
  prs: Map<
    number,
    { details: PrDetails; runs: CheckRun[]; delta: MainDelta; files?: FileChange[] }
  >;
  mainShas: string[];
  merged: Set<number>;
  departed?: Date;
  departureSince?: Date;
  /** Branch tips, and the commits and check runs the reader can see. */
  branches?: Map<string, string>;
  commits?: Map<string, GitCommit>;
  runsOn?: Map<string, CheckRun[]>;
}

export function fakeReader(w: World): TrainReader {
  const get = (n: number) => {
    const p = w.prs.get(n);
    if (!p) throw new Error(`no PR ${n}`);
    return p;
  };
  return {
    labeledPrs: async () => [...w.prs.keys()],
    labelEvents: async (n) => [labeled("alice", "User", minutesLater(n).toISOString())],
    pr: async (n) => get(n).details,
    prFiles: async (n) => get(n).files ?? [{ filename: "crates/core/src/lib.rs" }],
    prCommits: async (n) => [
      {
        message: `feat: PR ${n}\n\nWhy it changes.`,
        authorName: "Alice",
        authorEmail: "alice@example.com",
        login: "alice"
      },
      { message: "fix: review", authorName: "Bob", authorEmail: "bob@example.com", login: "bob" }
    ],
    mainSha: async () =>
      w.mainShas.length > 1 ? (w.mainShas.shift() ?? "m") : (w.mainShas[0] ?? "m"),
    compare: async (sha) =>
      [...w.prs.values()].find((p) => p.details.headSha === sha)?.delta ?? upToDate,
    checkRuns: async (sha) =>
      [...w.prs.values()].find((p) => p.details.headSha === sha)?.runs ?? w.runsOn?.get(sha) ?? [],
    statuses: async () => greenStatuses,
    isMerged: async (n) => w.merged.has(n),
    lastDeparture: async (_label, since) => {
      w.departureSince = since;
      return w.departed ?? null;
    },
    reviews: async () => [],
    codeowners: async () => "",
    branchSha: async (b) => w.branches?.get(b) ?? null,
    commit: async (sha) => {
      const c = w.commits?.get(sha);
      if (!c) throw new Error(`no commit ${sha}`);
      return c;
    }
  };
}

export const details = (n: number, o: Partial<PrDetails> = {}): PrDetails => ({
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

export type Call = [string, ...unknown[]];

export function recordingWriter(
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
    comment: rec("comment"),
    setBranch: rec("setBranch"),
    mergeInto: async (...a: unknown[]) => {
      await rec("mergeInto")(...a);
      return `c${calls.length}`.padEnd(40, "0");
    }
  };
}

export const throwingWriter: TrainWriter = {
  updateBranch: async () => assert.fail("dry run wrote: updateBranch"),
  merge: async () => assert.fail("dry run wrote: merge"),
  removeLabel: async () => assert.fail("dry run wrote: removeLabel"),
  comment: async () => assert.fail("dry run wrote: comment"),
  setBranch: async () => assert.fail("dry run wrote: setBranch"),
  mergeInto: async () => assert.fail("dry run wrote: mergeInto")
};

export const WORKFLOW_CHANGE: FileChange[] = [{ filename: ".github/workflows/ci.yaml" }];
/** A reader on which an owner approved every head: a workflow change may then merge. */
export const approvedReader = (w: World): TrainReader => ({
  ...fakeReader(w),
  codeowners: async () => ".github/ @carol\n",
  reviews: async (n) => [
    { state: "APPROVED", user: { login: "carol" }, commit_id: details(n).headSha }
  ]
});
export const names = (calls: Call[]) => calls.map((c) => c[0]);

export const BASE = "b".repeat(40);
export const commit = (
  sha: string,
  parents: string[],
  message: string,
  tree = `t-${sha}`
): GitCommit => ({
  sha,
  tree,
  parents,
  message,
  date: T0.toISOString()
});

/** PRs 1, 2 and 3 queued, all green on their own heads and all stale against main. */
export function staleQueue(): World {
  const stale = behind(["crates/core/x.rs"]);
  return {
    prs: new Map(
      [1, 2, 3].map((n) => [n, { details: details(n), runs: greenRuns(), delta: stale }])
    ),
    mainShas: [BASE],
    merged: new Set(),
    branches: new Map(),
    commits: new Map([[BASE, commit(BASE, ["p".repeat(40)], "feat: something on main", "t-main")]]),
    runsOn: new Map()
  };
}

/** Put a candidate of these PRs on `w`, built on `base`, with these runs on its tip. */
export function withCandidate(w: World, prs: number[], runs: CheckRun[], base = BASE): string {
  let parent = base;
  for (const n of prs) {
    const head = details(n).headSha;
    const sha = `m${n}`.padEnd(40, "0");
    w.commits?.set(sha, commit(sha, [parent, head], memberMessage(n, head), `t-after-${n}`));
    parent = sha;
  }
  w.branches?.set(cfg.candidateBranch, parent);
  w.runsOn?.set(parent, runs);
  return parent;
}

export const greenCandidate = () => greenRuns().map((r) => candidateRun(r));

/** Main moves only when the writer merges: each squash of #n makes main `M<n>`. */
export function landing(w: World, calls: Call[]): { reader: TrainReader; writer: TrainWriter } {
  let main = BASE;
  return {
    reader: { ...fakeReader(w), mainSha: async () => main },
    writer: {
      ...recordingWriter(calls),
      merge: async (n, sha, method, body) => {
        calls.push(body ? ["merge", n, sha, method, body] : ["merge", n, sha, method]);
        main = `M${n}`;
        w.merged.add(n);
      }
    }
  };
}
