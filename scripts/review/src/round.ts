// One review round: run the passes, verify, filter, and fold the result into the state.

import * as config from "../config.ts";
import { discussion, threadReplies } from "./feedback.ts";
import type { Dropped } from "./findings.ts";
import { applyFilters, dropKnown, verdictFor } from "./findings.ts";
import type { Loaded } from "./load.ts";
import type { Scheduled, Verified } from "./passes.ts";
import { applyVerification, Budget, collectCandidates, schedulePasses } from "./passes.ts";
import { contextBlock, generalPrompt, lensPrompt, recheckPrompt, verifyPrompt } from "./prompts.ts";
import type { ProofRecord } from "./proof.ts";
import type { ProofConfig, ProofSetup } from "./proof-round.ts";
import { recordsOf, reserveVerify, summarize } from "./proof-round.ts";
import { providerFor } from "./provider.ts";
import type { SummaryView } from "./render.ts";
import { judgementOf, roadmapLines } from "./roadmap.ts";
import { OWNS_FINDINGS, OWNS_GENERAL, OWNS_RECHECK, OWNS_VERIFY, PASS_SCHEMA } from "./schemas.ts";
import { addFindings, applyRecheck, isClosed, openFindings } from "./state.ts";
import type {
  Candidate,
  Finding,
  GeneralOutput,
  IssueComment,
  LensPick,
  PassResult,
  PassSpec,
  Provider,
  RecheckOutput,
  ReviewState,
  ReviewStatus,
  RoadmapJudgement,
  Round,
  RunPass,
  Skipped,
  VerifyOutput,
  VerifyVerdict
} from "./types.ts";

/** What a round reads; the comments are optional so a test can leave them out. */
export type RoundInput = Pick<
  Loaded,
  "meta" | "head" | "mergeBase" | "plan" | "prev" | "reviewComments" | "since"
> & {
  comments?: IssueComment[];
  /** internal-docs/platform-roadmap.md at the checkout, for the general pass's roadmap answer. */
  roadmapDoc?: string | null;
  /** `bca` offenders this PR added, already rendered; "" when it added none. */
  complexity?: string;
};

export interface Debug extends Verified {
  candidates: Candidate[];
  dropped: Dropped[];
  known: Dropped[];
}

export interface RoundOutcome {
  state: ReviewState;
  view: SummaryView;
  added: Finding[];
  closedNow: Finding[];
  results?: PassResult[];
  debug?: Debug;
}

interface Prompts {
  general: () => string;
  lens: (lens: LensPick) => string;
  recheck: () => string;
  verify: (candidates: readonly Candidate[], proofMax?: number) => string;
}

interface Exec {
  runPass: RunPass;
  cwd: string;
  graph: boolean;
  /** Proof runs: the mode and what the verify pass needs to run one. Absent in a bare Exec. */
  proof?: ProofSetup;
}

interface VerifyRun {
  verdicts: VerifyVerdict[] | null;
  result: PassResult<VerifyOutput> | null;
  skipped?: string | null;
  /** The proof ledger's records for this round's candidates; absent when none were made. */
  proofs?: Map<string, ProofRecord>;
  /** Why proofs were on but the verifier was not offered them. */
  proofNote?: string;
}

interface Sifted {
  findings: Finding[];
  notReviewed: string[];
  kept: Candidate[];
  possible: Candidate[];
  verify: VerifyRun;
  debug: Debug;
}

const cents = (n: number): number => Math.round(n * 100) / 100;

function passSpec(item: Scheduled, prompts: Prompts): PassSpec {
  if (item.kind === "general")
    return {
      name: "general",
      prompt: prompts.general(),
      schema: PASS_SCHEMA,
      owns: OWNS_GENERAL,
      effort: config.EFFORT.general,
      taskTokens: config.TASK_TOKENS.general
    };
  if (item.kind === "recheck")
    return {
      name: "recheck",
      prompt: prompts.recheck(),
      schema: PASS_SCHEMA,
      owns: OWNS_RECHECK,
      effort: config.EFFORT.recheck,
      taskTokens: config.TASK_TOKENS.recheck
    };
  return {
    name: item.lens.id,
    prompt: prompts.lens(item.lens),
    schema: PASS_SCHEMA,
    owns: OWNS_FINDINGS,
    effort: config.EFFORT.lens,
    taskTokens: config.TASK_TOKENS.lens
  };
}

/**
 * What makes two passes share a cached prefix. The prefix is the tool definitions (the output
 * schema among them), the system prompt and the request's own parameters, in that order, so
 * two passes share one exactly when all of those match. Since every pass sends one schema
 * (schemas.ts) and the same system prompt, what is left is the model and the effort.
 *
 * Before the shared schema this was the pass KIND, and a round wrote the ~32K-token prefix
 * once per kind: general, lens, recheck and verify each paid ~$0.15 for the same bytes.
 *
 * The endpoint is part of it because a cache lives at the provider: two passes on the same
 * model name at two base URLs share nothing, so the second must not wait for the first.
 */
export const prefixKey = (spec: Pick<PassSpec, "effort">, provider: Provider): string =>
  `${provider.baseUrl}|${provider.model}:${spec.effort}`;

// `Scheduled["kind"]` is three of provider.ts's four `PassKind`s, so it needs no mapping:
// verify is the fourth and is not scheduled (it runs after the finders, in `verify`).

interface Gate {
  opened: Promise<void>;
  open: () => void;
  /** Start the timer that opens it anyway: a pass that is slow to answer holds no one long. */
  arm: () => void;
  close: () => void;
}

/** A gate that opens once: on `open()`, or `ms` after `arm()`. `close` stops its timer. */
export function gate(ms: number): Gate {
  let open = () => {};
  const opened = new Promise<void>((resolve) => {
    open = resolve;
  });
  let timer: ReturnType<typeof setTimeout> | undefined;
  return {
    opened,
    open,
    arm: () => {
      timer ??= setTimeout(open, ms);
    },
    close: () => clearTimeout(timer)
  };
}

/**
 * Which pass each pass waits for before it starts: the first pass sharing its prefix. A
 * request reads a cached prefix only once an earlier request's response has started, so
 * passes started together each paid to write the same prefix (measured on #4168: lens and
 * verify first calls each wrote ~30K tokens and read none, ~$0.15 apiece).
 *
 * `prefixKey` says what sharing means. It used to be the pass kind, because each kind sent
 * its own output schema and a schema is a tool definition that opens the prompt; with one
 * shared schema (schemas.ts) it is the model and the effort, so a round's recheck now waits
 * behind its first lens rather than writing the prefix a second time.
 */
export function waitsFor<T>(run: readonly T[], kindOf: (item: T) => string): Map<T, T> {
  const out = new Map<T, T>();
  const leaders = new Map<string, T>();
  for (const item of run) {
    const leader = leaders.get(kindOf(item));
    if (leader === undefined) leaders.set(kindOf(item), item);
    else out.set(item, leader);
  }
  return out;
}

/** Run the scheduled passes, each starting once the pass it waits for has begun answering. */
async function runScheduled(
  run: readonly Scheduled[],
  budget: Budget,
  prompts: Prompts,
  exec: Exec
): Promise<PassResult[]> {
  const items = run.map((item) => ({
    item,
    spec: passSpec(item, prompts),
    provider: providerFor(item.kind)
  }));
  const waits = waitsFor(items, (i) => prefixKey(i.spec, i.provider));
  const gates = new Map(
    [...new Set(waits.values())].map((i) => [i, gate(config.STAGGER_MAX_WAIT_MS)])
  );
  try {
    return await Promise.all(
      items.map(async (entry) => {
        const before = waits.get(entry);
        if (before) await gates.get(before)?.opened;
        const mine = gates.get(entry);
        mine?.arm();
        try {
          const result = await exec.runPass<unknown>({
            ...entry.spec,
            ...(mine ? { onFirstResponse: mine.open } : {}),
            provider: entry.provider,
            budgetUsd: entry.item.cap,
            cwd: exec.cwd,
            graph: exec.graph
          });
          budget.settle(entry.item.cap, result.cost);
          return result;
        } finally {
          // A pass that ended without ever answering must not hold the ones behind it.
          mine?.open();
        }
      })
    );
  } finally {
    for (const g of gates.values()) g.close();
  }
}

async function verify(
  candidates: readonly Candidate[],
  budget: Budget,
  prompts: Prompts,
  exec: Exec
): Promise<VerifyRun> {
  if (!candidates.length) return { verdicts: [], result: null };
  const lane = await reserveVerify(candidates, budget, exec.proof);
  if (!lane) return { verdicts: null, result: null, skipped: "no budget left for the verifier" };
  const result = await exec.runPass<VerifyOutput>({
    name: "verify",
    prompt: prompts.verify(candidates, lane.proofMax),
    schema: PASS_SCHEMA,
    owns: OWNS_VERIFY,
    effort: config.EFFORT.verify,
    taskTokens: config.TASK_TOKENS.verify,
    provider: providerFor("verify"),
    budgetUsd: lane.cap,
    cwd: exec.cwd,
    graph: exec.graph,
    ...lane.pass
  });
  budget.settle(lane.cap, result.cost);
  const proofs = recordsOf(lane, candidates);
  return {
    verdicts: result.output?.results ?? null,
    result,
    skipped: result.ok ? null : `the verifier did not finish (${result.subtype})`,
    ...(proofs ? { proofs } : {}),
    ...(lane.note ? { proofNote: lane.note } : {})
  };
}

function promptsFor(load: RoundInput, repo: string, prior: readonly Finding[]): Prompts {
  const comments = load.comments ?? [];
  const context = contextBlock({
    repo,
    meta: load.meta,
    plan: load.plan,
    mergeBase: load.mergeBase,
    head: load.head,
    prior,
    since: load.since,
    bodyChars: config.PR_BODY_CHARS,
    conversation: discussion(comments, config.REVIEWER_LOGINS),
    complexity: load.complexity ?? ""
  });
  const max = config.MAX_FINDINGS_PER_PASS;
  const lines = roadmapLines(load.roadmapDoc);
  return {
    general: () =>
      generalPrompt({
        context,
        lenses: load.plan.lenses,
        maxFindings: max,
        roadmapLines: lines,
        checklist: load.plan.checklist
      }),
    lens: (lens) => lensPrompt({ lens, context, maxFindings: max }),
    recheck: () =>
      recheckPrompt({
        findings: prior,
        replies: threadReplies({
          reviewComments: load.reviewComments,
          issueComments: comments,
          findings: prior,
          reviewerLogins: config.REVIEWER_LOGINS
        }),
        context,
        since: load.since,
        mergeBase: load.mergeBase,
        head: load.head
      }),
    verify: (candidates, proofMax) =>
      verifyPrompt({
        candidates,
        context,
        mergeBase: load.mergeBase,
        head: load.head,
        maxFindings: max,
        proofMax
      })
  };
}

/** Passes' answers → findings to add, plus everything that was set aside and why. */
async function sift(
  load: RoundInput,
  results: readonly PassResult[],
  budget: Budget,
  prompts: Prompts,
  exec: Exec
): Promise<Sifted> {
  const recheck = results.find((r) => r.name === "recheck") as
    | PassResult<RecheckOutput>
    | undefined;
  const findings = applyRecheck(load.prev.findings, recheck?.output?.results ?? [], load.head);
  const { candidates, notReviewed } = collectCandidates(results);
  const { kept: fresh, known } = dropKnown(
    candidates,
    findings.filter((f) => !isClosed(f.status))
  );
  const v = await verify(fresh, budget, prompts, exec);
  const verified = applyVerification(fresh, v.verdicts, v.proofs, exec.proof?.mode);
  const { kept, dropped } = applyFilters(verified.confirmed, config);
  return {
    findings,
    notReviewed,
    kept,
    possible: verified.possible,
    verify: v,
    debug: { ...verified, candidates, dropped, known }
  };
}

function statusOf(results: readonly PassResult[]): ReviewStatus {
  const general = results.find((r) => r.name === "general");
  if (!general?.ok) return "incomplete";
  return results.every((r) => r.ok) ? "complete" : "partial";
}

interface RoundContext {
  load: RoundInput;
  state: ReviewState;
  added: Finding[];
  closedNow: Finding[];
  all: PassResult[];
  sifted: Sifted;
  skipped: Skipped[];
  budget: Budget;
  started: number;
}

/** `{proofs}` when a proof was recorded, else nothing: a round that ran none has no new keys. */
function proofsRecord(proofs: VerifyRun["proofs"]): Pick<Round, "proofs"> {
  const summary = summarize(proofs);
  return summary ? { proofs: summary } : {};
}

function roundRecord({
  load,
  state,
  added,
  closedNow,
  all,
  sifted,
  budget,
  started
}: RoundContext): Round {
  return {
    sha: load.head.slice(0, 9),
    at: new Date().toISOString(),
    mode: load.plan.mode,
    status: state.status,
    verdict: state.verdict,
    cost: cents(budget.spent),
    ms: Date.now() - started,
    lines: load.plan.size.lines,
    lenses: load.plan.lenses.map((l) => l.id),
    added: added.map((f) => f.id),
    closed: closedNow.map((f) => f.id),
    candidates: sifted.debug.candidates.length,
    rejected: sifted.debug.rejected.length,
    filtered: sifted.debug.dropped.length + sifted.debug.known.length,
    passes: Object.fromEntries(
      all.map((r) => [
        r.name,
        {
          ok: r.ok,
          subtype: r.subtype,
          cost: cents(r.cost),
          ms: r.ms,
          turns: r.turns,
          tools: r.tools,
          ...(r.usage ? { usage: r.usage } : {}),
          ...(r.first ? { first: r.first } : {}),
          // Which price table the pass's `cost` came from, when it is not the ordinary
          // one: `unknown` means the cap it ran under was priced for another model, so a
          // round from a third-party trial can be read later without guessing (llm.ts,
          // `costBasisOf`). `list` is left out because it is what absence already means,
          // and every Anthropic pass is on it -- recording it would put the field on every
          // pass of every round to say nothing.
          ...(r.costBasis && r.costBasis !== "list" ? { costBasis: r.costBasis } : {})
        }
      ])
    ),
    ...proofsRecord(sifted.verify.proofs)
  };
}

function viewOf({
  load,
  state,
  closedNow,
  all,
  sifted,
  skipped,
  budget,
  started
}: RoundContext): SummaryView {
  const general = all.find((r) => r.name === "general");
  const why = general?.error ? `: ${general.error.slice(0, 200)}` : "";
  return {
    mode: load.plan.mode,
    since: load.since,
    lenses: load.plan.lenses,
    skippedLenses: [
      ...load.plan.droppedLenses,
      ...skipped,
      ...(sifted.verify.skipped ? [{ id: "verify", reason: sifted.verify.skipped }] : [])
    ],
    checklist: load.plan.checklist,
    droppedChecklist: load.plan.droppedChecklist,
    stepBackAfter: config.STEP_BACK_ROUNDS,
    failedPasses: all.filter((r) => !r.ok),
    notReviewed: sifted.notReviewed,
    ignored: load.plan.ignored,
    large: load.plan.large,
    size: load.plan.size,
    largeLimit: config.LARGE_PR_LINES,
    dropped: [...sifted.debug.dropped, ...sifted.debug.rejected, ...sifted.debug.known],
    closedNow,
    cost: budget.spent,
    ms: Date.now() - started,
    ...proofsRecord(sifted.verify.proofs),
    ...(sifted.verify.proofNote ? { proofNote: sifted.verify.proofNote } : {}),
    reason:
      state.status === "incomplete"
        ? `The general pass did not finish (\`${general?.subtype ?? "no_result"}\`${why}).`
        : null
  };
}

/**
 * This round's roadmap judgement. It is for this head only: a stale one must not outlive
 * a pass that did not finish. An incremental pass reads the latest changes, so it can
 * find behaviour an earlier push lacked but never unsee what an earlier push added: a
 * `changed` already on the PR stays until a full review says otherwise.
 */
function roadmapJudgement(
  load: RoundInput,
  results: readonly PassResult[]
): RoadmapJudgement | undefined {
  const general = results.find((r) => r.name === "general") as
    | PassResult<GeneralOutput>
    | undefined;
  const fresh = judgementOf(
    general?.ok ? general.output?.roadmap : undefined,
    new Set(roadmapLines(load.roadmapDoc).map((l) => l.id))
  );
  const prior = load.prev.roadmap;
  const incremental = load.plan.mode === "incremental";
  if (incremental && fresh?.behaviour === "unchanged" && prior?.behaviour === "changed")
    return prior;
  return fresh;
}

/** Run a round and return the next state plus what the summary needs to say. */
export async function runRound({
  load,
  repo,
  runPass,
  cwd,
  graph,
  proof
}: {
  load: RoundInput;
  repo: string;
  runPass: RunPass;
  cwd: string;
  graph: boolean;
  /** Proof runs; the mode defaults to `REVIEW_PROOF`, which is `off` unless a person set it. */
  proof?: ProofConfig;
}): Promise<RoundOutcome> {
  const started = Date.now();
  const exec: Exec = {
    runPass,
    cwd,
    graph,
    proof: {
      ...(proof ?? { mode: config.PROOF_MODE }),
      head: load.head,
      mergeBase: load.mergeBase,
      cwd,
      startedAt: started
    }
  };
  const prior = openFindings(load.prev);
  const budget = new Budget(config.BUDGET.total, config.BUDGET.overshoot);
  // Every push rechecks what is open, incremental or not: after a force-push a fix
  // must still be able to close a finding.
  const { run, skipped } = schedulePasses({
    lenses: load.plan.lenses,
    needRecheck: prior.length > 0,
    budget,
    caps: config.BUDGET
  });
  const prompts = promptsFor(load, repo, prior);
  const results = await runScheduled(run, budget, prompts, exec);
  const sifted = await sift(load, results, budget, prompts, exec);

  const all: PassResult[] = sifted.verify.result ? [...results, sifted.verify.result] : results;
  const added = addFindings({ ...load.prev, findings: sifted.findings }, sifted.kept, load.head);
  const state: ReviewState = {
    ...load.prev,
    head: load.head,
    base: load.mergeBase,
    status: statusOf(all),
    findings: added.findings,
    next: added.next,
    possible: sifted.possible.map(({ title, file, line, severity, category, why, proof }) => ({
      title,
      file,
      line,
      severity,
      category,
      why: why ?? "",
      ...(proof ? { proof: proof.outcome } : {})
    }))
  };
  state.verdict = verdictFor(openFindings(state));
  const judgement = roadmapJudgement(load, results);
  if (judgement) state.roadmap = judgement;
  else delete state.roadmap;
  const wasClosed = new Set(load.prev.findings.filter((f) => isClosed(f.status)).map((f) => f.id));
  const closedNow = state.findings.filter((f) => isClosed(f.status) && !wasClosed.has(f.id));
  const ctx: RoundContext = {
    load,
    state,
    added: added.added,
    closedNow,
    all,
    sifted,
    skipped,
    budget,
    started
  };
  state.rounds = [...load.prev.rounds, roundRecord(ctx)];
  return {
    state,
    view: viewOf(ctx),
    added: added.added,
    closedNow,
    results: all,
    debug: sifted.debug
  };
}
