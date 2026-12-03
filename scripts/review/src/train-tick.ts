// One tick of the merge train: read the queue, decide for its head, carry out that one
// action, and move on only when the PR left the train (merged or ejected). Every tick
// re-derives everything from the API, so running it twice, or on any trigger, is safe.
// Reads and writes come in through `TrainReader` and `TrainWriter`, so the tests drive it
// with fixtures and a dry run swaps the writer for one that only prints.

import { HIGH_RISK } from "../config.ts";
import { parseCodeowners } from "./codeowners.ts";
import type {
  CheckRun,
  Decision,
  FileChange,
  HeadReview,
  LabelEvent,
  MainDelta,
  PrFacts,
  StatusEntry
} from "./train.ts";
import { decide, ejectComment, headApproval, labeledByPerson, order } from "./train.ts";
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
  merge(n: number, sha: string, method: TrainConfig["mergeMethod"]): Promise<void>;
  removeLabel(n: number, label: string): Promise<void>;
  comment(n: number, body: string): Promise<void>;
}

/** The writer for a dry run: prints each write and makes none. */
export function dryWriter(log: (line: string) => void): TrainWriter {
  return {
    updateBranch: async (n, sha) => log(`  would update-branch #${n} (expected head ${sha})`),
    merge: async (n, sha, method) => log(`  would merge #${n} by ${method} at ${sha}`),
    removeLabel: async (n, label) => log(`  would remove label ${label} from #${n}`),
    comment: async (n, body) => log(`  would comment on #${n}: ${body.split("\n").at(-1)}`)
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
}

type Outcome = "next" | "stop";

interface Gathered {
  details: PrDetails;
  mainSha: string;
  decision: Decision;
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
  const decision = decide(
    { pr, checkRuns, statuses, delta, approval, since: clock, now: opts.now },
    cfg
  );
  return { details, mainSha, decision };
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
  const n = g.details.number;
  try {
    await t.writer.merge(n, g.details.headSha, t.cfg.mergeMethod);
    t.opts.log("  -> the next PR");
    return "next";
  } catch (e) {
    if (!(e instanceof WriteError)) throw e;
    // A merge that may have happened is checked before anything else is concluded.
    if (await t.reader.isMerged(n)) {
      t.opts.log("  merged (the answer was lost, the PR says so)");
      return "next";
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
    return "next";
  }
}

/** Decide for one PR and act. Main moving between the read and the merge re-decides. */
async function step(t: Train, n: number, since: Date | null): Promise<Outcome> {
  for (let attempt = 1; attempt <= 3; attempt++) {
    const g = await gather(t, n, since);
    const d = g.decision;
    t.opts.log(`#${n} ${g.details.title}\n  ${d.action}: ${d.why}`);
    switch (d.action) {
      case "wait":
        return "stop";
      case "stall":
        // An outage stalls every PR alike: stop the tick rather than eject the queue.
        await eject(t, g, `stalled: ${d.why}`);
        return "stop";
      case "eject":
        await eject(t, g, d.why);
        // A timeout may be a runner outage holding every PR alike: one per tick, never
        // the whole queue in one go.
        return d.halt ? "stop" : "next";
      case "refresh":
        return refresh(t, g);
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
  for (const p of prs.slice(0, opts.maxPrs ?? 10)) {
    const since = front && front > p.labeledAt ? front : p.labeledAt;
    if ((await step(t, p.number, since)) === "stop") return;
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
  const t: Train = { reader, writer: dryWriter(opts.log), cfg, opts };
  for (const n of prs) await step(t, n, null);
}
