// One tick of the merge train: read the queue, decide for its head, carry out that one
// action, and move on only when the PR left the train (merged or ejected). A stale PR
// is tested on the candidate branch with the green PRs queued behind it
// (`viaCandidate`), so one CI run can land several. Every tick
// re-derives everything from the API, so running it twice, or on any trigger, is safe.
// Reads and writes come in through `TrainReader` and `TrainWriter`, so the tests drive it
// with fixtures and a dry run swaps the writer for one that only prints.

import { HIGH_RISK } from "../config.ts";
import { parseCodeowners } from "./codeowners.ts";
import type {
  CandidatePlan,
  CheckRun,
  Decision,
  FileChange,
  GitCommit,
  HeadReview,
  LabelEvent,
  MainDelta,
  PrCommit,
  PrFacts,
  StatusEntry
} from "./train.ts";
import {
  canRide,
  decide,
  ejectComment,
  headApproval,
  labeledByPerson,
  memberMessage,
  memberOf,
  order,
  parseCandidate,
  planCandidate,
  squashBody
} from "./train.ts";
import type { TrainConfig } from "./train-config.ts";

export interface PrDetails extends Omit<PrFacts, "files" | "filesComplete"> {
  title: string;
  author: string;
  changedFiles: number;
  headCommittedAt: Date;
}

export interface TrainReader {
  /** Open PRs carrying the label. */
  labeledPrs(label: string): Promise<number[]>;
  labelEvents(n: number): Promise<LabelEvent[]>;
  pr(n: number): Promise<PrDetails>;
  prFiles(n: number): Promise<FileChange[]>;
  /** The PR's commits, oldest first: their messages rebuild the squash body. */
  prCommits(n: number): Promise<PrCommit[]>;
  mainSha(branch: string): Promise<string>;
  /** Main's changes the head does not contain: compare head...main. */
  compare(headSha: string, mainSha: string): Promise<MainDelta>;
  /** Check runs on the head, each with the workflow file of the run that made it. */
  checkRuns(sha: string): Promise<CheckRun[]>;
  /** Every status on the head, newest first, with its creator. */
  statuses(sha: string): Promise<StatusEntry[]>;
  reviews(n: number): Promise<HeadReview[]>;
  /** CODEOWNERS on the default branch ("" when there is none). */
  codeowners(branch: string): Promise<string>;
  isMerged(n: number): Promise<boolean>;
  /**
   * When a PR last left the train, so the next one reached the front: the newest of a
   * merged PR still carrying the label (a merge keeps it) and the train's own eject
   * comment. Null when neither is found.
   */
  lastDeparture(label: string, since: Date): Promise<Date | null>;
  /** A branch's tip, or null when there is no such branch. */
  branchSha(branch: string): Promise<string | null>;
  commit(sha: string): Promise<GitCommit>;
}

/** A write's failure, classified by the caller's adapter from the HTTP answer. */
export class WriteError extends Error {
  readonly status: number | null;
  constructor(message: string, status: number | null) {
    super(message);
    this.name = "WriteError";
    this.status = status;
  }
}

export interface TrainWriter {
  updateBranch(n: number, expectedHeadSha: string): Promise<void>;
  /** `body`, when given, is the squash commit's body; the title stays the repo default. */
  merge(n: number, sha: string, method: TrainConfig["mergeMethod"], body?: string): Promise<void>;
  removeLabel(n: number, label: string): Promise<void>;
  comment(n: number, body: string): Promise<void>;
  /**
   * Point a branch the train owns at `sha`: delete it and create it again. The candidate
   * is reset to main this way; its members then arrive as new commits (`mergeInto`).
   */
  setBranch(branch: string, sha: string): Promise<void>;
  /** The merges API: merge `headSha` into `branch`. The new commit, or null when the branch has it already. */
  mergeInto(branch: string, headSha: string, message: string): Promise<string | null>;
}

/** The writer for a dry run: prints each write and makes none. */
export function dryWriter(log: (line: string) => void): TrainWriter {
  return {
    updateBranch: async (n, sha) => log(`  would update-branch #${n} (expected head ${sha})`),
    merge: async (n, sha, method, body) =>
      log(`  would merge #${n} by ${method} at ${sha}${body ? ` with "${body}"` : ""}`),
    removeLabel: async (n, label) => log(`  would remove label ${label} from #${n}`),
    comment: async (n, body) => log(`  would comment on #${n}: ${body.split("\n").at(-1)}`),
    setBranch: async (branch, sha) => log(`  would point ${branch} at ${sha}`),
    mergeInto: async (branch, sha) => {
      log(`  would merge ${sha} into ${branch}`);
      return `dry-run-${sha}`;
    }
  };
}

/**
 * Dry unless the caller asked for `--live`, and dry whatever it asked when
 * MERGE_TRAIN_DRY_RUN is 1: nothing writes by accident, a local `gh` login included.
 */
export function isDryRun(live: boolean, env: Record<string, string | undefined>): boolean {
  return !live || env.MERGE_TRAIN_DRY_RUN === "1";
}

/** The writer a run uses: the live one only when it is not a dry run. */
export function writerFor(dryRun: boolean, live: TrainWriter, log: (line: string) => void) {
  return dryRun ? dryWriter(log) : live;
}

export interface TickOptions {
  now: Date;
  runUrl?: string;
  log: (line: string) => void;
  /** At most this many PRs leave the train in one tick. */
  maxPrs?: number;
  /** The writer only prints: nothing a write would change can be read back. */
  dryRun?: boolean;
}

type Outcome = "next" | "stop";

interface Gathered {
  details: PrDetails;
  pr: PrFacts;
  mainSha: string;
  decision: Decision;
  /** The decision were the PR up to date with main: `merge` means green on its own head. */
  own: Decision;
}

interface QueueEntry {
  number: number;
  labeledAt: Date | null;
}

/** What one tick works with: its reads, its writes, its settings and its clock. */
interface Train {
  reader: TrainReader;
  writer: TrainWriter;
  cfg: TrainConfig;
  opts: TickOptions;
}

async function gather(
  { reader, cfg, opts }: Train,
  n: number,
  since: Date | null
): Promise<Gathered> {
  const details = await reader.pr(n);
  const files = await reader.prFiles(n);
  const mainSha = await reader.mainSha(details.defaultBranch);
  const [delta, checkRuns, statuses, reviews, owners] = await Promise.all([
    reader.compare(details.headSha, mainSha),
    reader.checkRuns(details.headSha),
    reader.statuses(details.headSha),
    reader.reviews(n),
    reader.codeowners(details.defaultBranch)
  ]);
  const pr: PrFacts = { ...details, files, filesComplete: files.length >= details.changedFiles };
  const approval = headApproval({
    files: files.flatMap((f) =>
      f.previous_filename ? [f.filename, f.previous_filename] : [f.filename]
    ),
    reviews,
    author: details.author,
    headSha: details.headSha,
    rules: parseCodeowners(owners),
    highRisk: HIGH_RISK
  });
  const clock = since && since > details.headCommittedAt ? since : details.headCommittedAt;
  const input = { pr, checkRuns, statuses, delta, approval, since: clock, now: opts.now };
  const decision = decide(input, cfg);
  const own = decide({ ...input, delta: { behindBy: 0, files: [], complete: true } }, cfg);
  return { details, pr, mainSha, decision, own };
}

async function eject({ writer, cfg, opts }: Train, g: Gathered, why: string): Promise<void> {
  const n = g.details.number;
  // The label first: once it is gone no later tick picks the PR up, so a failed or
  // retried comment can never be posted twice.
  await writer.removeLabel(n, cfg.label);
  await writer.comment(n, ejectComment(cfg.label, why, g.details.headSha, opts.runUrl));
}

async function refresh(t: Train, g: Gathered): Promise<Outcome> {
  try {
    await t.writer.updateBranch(g.details.number, g.details.headSha);
    t.opts.log("  -> wait for CI on the refreshed head");
    return "stop";
  } catch (e) {
    if (!(e instanceof WriteError)) throw e;
    if (/expected head sha/i.test(e.message)) {
      t.opts.log("  the head moved under the update; the next tick re-reads it");
      return "stop";
    }
    if (e.status === null || e.status >= 500) {
      t.opts.log(`  update-branch failed transiently (${e.message}); the next tick retries`);
      return "stop";
    }
    const why = /conflict/i.test(e.message)
      ? "updating with main hit a merge conflict"
      : `updating with main failed: ${e.message}`;
    await eject(t, g, why);
    return "next";
  }
}

async function merge(t: Train, g: Gathered): Promise<Outcome> {
  const out = await tryMerge(t, g);
  if (out === "merged") t.opts.log("  -> the next PR");
  return out === "stop" ? "stop" : "next";
}

async function tryMerge(
  t: Train,
  g: Gathered,
  body?: string
): Promise<"merged" | "ejected" | "stop"> {
  const n = g.details.number;
  try {
    if (body) await t.writer.merge(n, g.details.headSha, t.cfg.mergeMethod, body);
    else await t.writer.merge(n, g.details.headSha, t.cfg.mergeMethod);
    return "merged";
  } catch (e) {
    if (!(e instanceof WriteError)) throw e;
    // A merge that may have happened is checked before anything else is concluded.
    if (await t.reader.isMerged(n)) {
      t.opts.log("  merged (the answer was lost, the PR says so)");
      return "merged";
    }
    // 409: the head moved. 405 "Base branch was modified": main moved under the merge.
    // Both are races the next tick re-decides, never a reason to eject.
    const race =
      e.status === 409 || (e.status === 405 && /base branch was modified/i.test(e.message));
    if (race || e.status === null || e.status >= 500) {
      t.opts.log(`  not merged (${e.message}); the next tick re-reads the PR`);
      return "stop";
    }
    await eject(t, g, `the merge was refused: ${e.message}`);
    return "ejected";
  }
}

/** A wait, a stall or an eject: the decisions that neither merge nor refresh. */
async function settle(t: Train, g: Gathered, d: Decision): Promise<Outcome> {
  switch (d.action) {
    case "stall":
      // An outage stalls every PR alike: stop the tick rather than eject the queue.
      await eject(t, g, `stalled: ${d.why}`);
      return "stop";
    case "eject":
      await eject(t, g, d.why);
      // A timeout may be a runner outage holding every PR alike: one per tick, never
      // the whole queue in one go.
      return d.halt ? "stop" : "next";
    default:
      return "stop";
  }
}

// --- The candidate ----------------------------------------------------------------------

/** The candidate's commits, newest first along first parents, down to its base. */
async function candidateChain(t: Train, tip: string): Promise<GitCommit[]> {
  const out: GitCommit[] = [];
  let sha: string | undefined = tip;
  while (sha && out.length <= t.cfg.batchMax) {
    const c = await t.reader.commit(sha);
    out.push(c);
    if (!memberOf(c)) break;
    sha = c.parents[0];
  }
  return out;
}

/**
 * The head and the green PRs queued behind it that can ride with it, up to `batch_max`:
 * the first PR that is not green or cannot ride ends the batch.
 */
async function gatherRiders(
  t: Train,
  head: Gathered,
  rest: readonly QueueEntry[]
): Promise<Gathered[]> {
  const riders: Gathered[] = [head];
  for (const p of rest) {
    if (riders.length >= t.cfg.batchMax) break;
    const g = await gather(t, p.number, p.labeledAt);
    if (g.own.action !== "merge" || !canRide(g.pr, t.cfg)) break;
    riders.push(g);
  }
  return riders;
}

/** The candidate branch as it stands: its members, main's changes since its base, its CI. */
async function readCandidate(t: Train, mainSha: string) {
  const tip = await t.reader.branchSha(t.cfg.candidateBranch);
  const candidate = tip ? parseCandidate(await candidateChain(t, tip)) : null;
  const [mainDelta, checkRuns] = await Promise.all([
    candidate && candidate.base !== mainSha ? t.reader.compare(candidate.base, mainSha) : null,
    candidate ? t.reader.checkRuns(candidate.sha) : []
  ]);
  return { candidate, mainDelta, checkRuns };
}

/**
 * The head is stale and can ride: test main + the head (+ the green PRs queued behind
 * it) on the candidate branch, and land them when that is green. The PR's branch is
 * never touched.
 */
async function viaCandidate(t: Train, head: Gathered, rest: readonly QueueEntry[]) {
  // Green on its own head first, so a PR that is red anyway never spends a candidate run.
  if (head.own.action !== "merge") {
    t.opts.log(`  before a candidate: ${head.own.action}: ${head.own.why}`);
    return settle(t, head, head.own);
  }
  const riders = await gatherRiders(t, head, rest);
  const plan = planCandidate(
    {
      riders: riders.map((g) => ({
        number: g.details.number,
        headSha: g.details.headSha,
        files: g.pr.files
      })),
      ...(await readCandidate(t, head.mainSha)),
      mainSha: head.mainSha,
      now: t.opts.now
    },
    t.cfg
  );
  t.opts.log(`  candidate: ${plan.action}: ${plan.why}`);
  return actOnPlan(t, head, riders, plan);
}

/** Carry out the candidate plan for this batch of riders. */
async function actOnPlan(
  t: Train,
  head: Gathered,
  riders: readonly Gathered[],
  plan: CandidatePlan
): Promise<Outcome> {
  const byNumber = (n: number) => riders.find((g) => g.details.number === n);
  switch (plan.action) {
    case "wait":
      return "stop";
    case "eject": {
      const g = byNumber(plan.number);
      if (!g) return "stop";
      await eject(t, g, plan.why);
      return plan.halt ? "stop" : "next";
    }
    case "build":
      return build(
        t,
        head,
        plan.riders.flatMap((r) => byNumber(r.number) ?? [])
      );
    case "land":
      return land(t, plan, riders, head.mainSha);
  }
}

/** One member merged onto the candidate: its merge commit, or why the build stops there. */
type Merged = { sha: string } | { leftOut: true } | { outcome: Outcome };

/**
 * Merge one member onto the candidate. `first`: nothing is on it yet, so a member that
 * cannot be merged decides the whole build rather than being left out.
 */
async function mergeMember(t: Train, head: Gathered, g: Gathered, first: boolean): Promise<Merged> {
  const n = g.details.number;
  try {
    const sha = await t.writer.mergeInto(
      t.cfg.candidateBranch,
      g.details.headSha,
      memberMessage(n, g.details.headSha)
    );
    if (sha !== null) return { sha };
    if (first) {
      await eject(t, g, "main already contains its head: there is nothing to merge");
      return { outcome: "next" };
    }
    t.opts.log(`  #${n}: main already contains its head; left out`);
    return { leftOut: true };
  } catch (e) {
    if (first) return { outcome: await cannotBuild(t, head, e) };
    if (!(e instanceof WriteError)) throw e;
    // A PR that conflicts only with the ones ahead of it waits for them to land.
    t.opts.log(`  #${n} left out (${e.message}); it is tried again once the PRs ahead land`);
    return { leftOut: true };
  }
}

/**
 * Build the candidate in place: point the candidate branch at main, then merge each
 * member onto it with the merges API. Each merge is a new commit pushed to the branch,
 * which is what starts ci.yaml there: its `push` trigger has `paths-ignore`, and GitHub
 * runs a path-filtered workflow for no push that brings no new commit, so a branch
 * created at a commit that already exists (the old build on a scratch branch, then the
 * candidate created at its tip) never got CI at all.
 *
 * Every merge is a push, so the commits before the last one start runs too; ci.yaml's
 * concurrency group for the branch cancels them, and the train reads CI on the tip's sha
 * only, so they never count (`planCandidate`). A build that stops early (a later member
 * conflicts, the tick dies) leaves a shorter candidate: main plus the members merged so
 * far, whose own push CI tests what it holds, and only those members can land from it.
 * Each build starts again from main, never from the candidate's last tip.
 */
async function build(t: Train, head: Gathered, members: readonly Gathered[]): Promise<Outcome> {
  try {
    await t.writer.setBranch(t.cfg.candidateBranch, head.mainSha);
  } catch (e) {
    return cannotBuild(t, head, e);
  }
  const added: Gathered[] = [];
  for (const g of members) {
    const merged = await mergeMember(t, head, g, added.length === 0);
    if ("outcome" in merged) return merged.outcome;
    if (!("sha" in merged)) break;
    added.push(g);
  }
  if (added.length === 0) return "stop";
  const list = added.map((g) => `#${g.details.number}`).join(", ");
  t.opts.log(`  -> wait for CI on ${t.cfg.candidateBranch} (${list})`);
  return "stop";
}

/**
 * The head could not go on a candidate. A conflict with main ejects it; anything else
 * (GitHub refusing the App the branch, a ruleset say) falls back to update-branch on the PR.
 */
async function cannotBuild(t: Train, head: Gathered, e: unknown): Promise<Outcome> {
  if (!(e instanceof WriteError)) throw e;
  if (e.status === null || e.status >= 500) {
    t.opts.log(`  building the candidate failed transiently (${e.message}); the next tick retries`);
    return "stop";
  }
  if (e.status === 409) {
    await eject(t, head, "merging it with main hit a merge conflict");
    return "next";
  }
  t.opts.log(`  no candidate (${e.message}); refreshing the PR itself instead`);
  return refresh(t, head);
}

/**
 * Squash-merge the candidate's PRs in order. Before each, main must be where the last
 * one left it; after each, when the candidate was built on this main, main's tree must
 * be the candidate's tree at that PR, so what lands is what CI tested. Only then does
 * the squash carry `TESTED_TRAILER`, which lets main's push CI skip a tested tree.
 */
async function land(
  t: Train,
  plan: Extract<CandidatePlan, { action: "land" }>,
  riders: readonly Gathered[],
  mainSha: string
): Promise<Outcome> {
  let expected = mainSha;
  for (const m of plan.members) {
    const g = riders.find((r) => r.details.number === m.number);
    if (!g) return "stop";
    if (!t.opts.dryRun && (await t.reader.mainSha(g.details.defaultBranch)) !== expected) {
      t.opts.log("  main moved while landing; the next tick decides again");
      return "stop";
    }
    const body = plan.exact
      ? squashBody(await t.reader.prCommits(m.number), g.details.author, m.sha)
      : undefined;
    const out = await tryMerge(t, g, body);
    if (out !== "merged") return "stop";
    if (t.opts.dryRun) continue;
    expected = await t.reader.mainSha(g.details.defaultBranch);
    const tree = (await t.reader.commit(expected)).tree;
    if (plan.exact && tree !== m.tree) {
      t.opts.log(
        `::error::#${m.number} landed as ${expected.slice(0, 10)} with tree ${tree.slice(0, 10)}, not the tree CI tested (${m.tree.slice(0, 10)}); the train stops`
      );
      return "stop";
    }
    t.opts.log(`  merged #${m.number}`);
  }
  return "stop";
}

/**
 * Decide for the PR at `prs[i]` and act; the PRs after it may ride its candidate. Main
 * moving between the read and the merge re-decides.
 */
async function step(
  t: Train,
  prs: readonly QueueEntry[],
  i: number,
  since: Date | null
): Promise<Outcome> {
  const entry = prs[i];
  if (!entry) return "stop";
  const n = entry.number;
  for (let attempt = 1; attempt <= 3; attempt++) {
    const g = await gather(t, n, since);
    const d = g.decision;
    t.opts.log(`#${n} ${g.details.title}\n  ${d.action}: ${d.why}`);
    switch (d.action) {
      case "wait":
      case "stall":
      case "eject":
        return settle(t, g, d);
      case "refresh":
        return canRide(g.pr, t.cfg) ? viaCandidate(t, g, prs.slice(i + 1)) : refresh(t, g);
      case "merge":
        if ((await t.reader.mainSha(g.details.defaultBranch)) !== g.mainSha) {
          t.opts.log("  main moved since the read; deciding again");
          continue;
        }
        return merge(t, g);
    }
  }
  t.opts.log("  main kept moving; the next tick tries again");
  return "stop";
}

/** The queue: open PRs a person labeled, oldest label first. */
export async function queue(
  reader: TrainReader,
  cfg: TrainConfig,
  log: (line: string) => void
): Promise<{ number: number; labeledAt: Date }[]> {
  const out: { number: number; labeledAt: Date }[] = [];
  for (const n of await reader.labeledPrs(cfg.label)) {
    const at = labeledByPerson(await reader.labelEvents(n), cfg.label);
    if (at) out.push({ number: n, labeledAt: at });
    else log(`#${n}: the last ${cfg.label} label was not added by a person; skipped`);
  }
  return order(out);
}

export async function tick(
  reader: TrainReader,
  writer: TrainWriter,
  cfg: TrainConfig,
  opts: TickOptions
): Promise<void> {
  const prs = await queue(reader, cfg, opts.log);
  if (prs.length === 0) {
    opts.log(`No open PR carries ${cfg.label}.`);
    return;
  }
  opts.log(`Queue: ${prs.map((p) => `#${p.number}`).join(", ")}`);
  const t: Train = { reader, writer, cfg, opts };
  // The stall and timeout clocks start no earlier than the moment a PR reached the front
  // of the queue: time spent waiting behind other PRs is not its own CI being slow.
  // Read back to the oldest label in the queue: a departure before it cannot matter.
  const oldest = prs[0]?.labeledAt ?? opts.now;
  let front = await reader.lastDeparture(cfg.label, oldest);
  const max = Math.min(prs.length, opts.maxPrs ?? 10);
  for (let i = 0; i < max; i++) {
    const p = prs[i];
    if (!p) break;
    const since = front && front > p.labeledAt ? front : p.labeledAt;
    if ((await step(t, prs, i, since)) === "stop") return;
    front = opts.now;
  }
}

/** Dry-run only: what the train would decide for each of these PRs, were it at the head. */
export async function survey(
  reader: TrainReader,
  cfg: TrainConfig,
  prs: readonly number[],
  opts: TickOptions
): Promise<void> {
  const t: Train = { reader, writer: dryWriter(opts.log), cfg, opts: { ...opts, dryRun: true } };
  for (const n of prs) await step(t, [{ number: n, labeledAt: null }], 0, null);
}
