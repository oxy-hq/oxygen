// The merge train's decisions, from API data only. No I/O here: ../merge-train.ts reads
// GitHub, calls `decide`, and carries out the one action it returns.
//
// What a tick does for the PR at the head of the queue, in this order:
//   eject   a draft, a fork, a base other than main, a conflict, a red required check,
//           a required check still unfinished past the timeout
//   refresh main moved since the head's merge base and touched a crate the PR touches
//           (or anything in `always_refresh`): update-branch, then wait for green
//   stall   no required check or status at all past `stall_minutes`: never merge
//   wait    a required check or status not finished yet
//   merge   every required check and status green on this exact head
//
// A refresh is a candidate when the PR can ride one (`planCandidate`): the train tests
// main plus the stale PR, and the green PRs queued behind it, on a branch of its own,
// and squash-merges them in order when that run is green. update-branch on the PR
// itself is left for a PR that changes a workflow file `candidate_workflows` does not
// list, and for a docs-only PR.

import type { RiskArea } from "../config.ts";
import type { OwnerRule } from "./codeowners.ts";
import { evaluateRisk } from "./gate.ts";
import type { TrainConfig } from "./train-config.ts";
import { nameMatcher, pathMatcher } from "./train-config.ts";

/** A changed file, as the PR file listing and the compare API both give it. */
export interface FileChange {
  filename: string;
  previous_filename?: string;
}

export interface CheckRun {
  /** Higher is newer: a re-run attempt in the same suite gets a new id. */
  id?: number;
  name: string;
  status: string;
  conclusion: string | null;
  /** The app that created the run: only `cfg.checkApp`'s count. */
  app?: { slug: string } | null;
  /** The workflow file whose run produced this check, from the Actions API; only `cfg.checkWorkflows` count. */
  workflow?: CheckWorkflow | null;
}

/** The Actions workflow run a check run belongs to (its check suite), from the runs API. */
export interface CheckWorkflow {
  path: string;
  event: string;
  suiteId: number;
  createdAt: string;
  /** The run's branch: a candidate's runs count only from the candidate branch. */
  headBranch?: string | null;
}

/** One commit status, from the statuses list (newest first), which names its creator. */
export interface StatusEntry {
  context: string;
  state: string;
  creator?: { login: string } | null;
  /**
   * The Actions run the status's `target_url` names, looked up by id by the reader; null
   * when it names none in this repo. A consistency check, not proof (see trustedStatuses).
   */
  run?: StatusRun | null;
}

export interface StatusRun {
  path: string;
  event: string;
  headBranch: string | null;
}

/**
 * Whether a person may let the train merge a HIGH_RISK change, judged by the train itself
 * from the PR's reviews and the default branch's CODEOWNERS (never from a status anyone
 * with `statuses: write` could post): `none` touches no HIGH_RISK path, `approved` by an
 * owner who is not the author on this exact head, `stale` approved only on an earlier
 * head (a refresh moves the head), `missing` not approved at all.
 */
export interface HeadApproval {
  state: "none" | "approved" | "stale" | "missing";
  why: string;
}

/** What main did since the head's merge base: the compare API, head...main. */
export interface MainDelta {
  /** Commits on main the head does not contain. */
  behindBy: number;
  files: FileChange[];
  /** False when the API listing was capped, so some changed files may be missing. */
  complete: boolean;
}

export interface PrFacts {
  number: number;
  draft: boolean;
  fromFork: boolean;
  baseRef: string;
  defaultBranch: string;
  headSha: string;
  /** The REST `mergeable_state`: `dirty` is a conflict. */
  mergeableState: string;
  files: FileChange[];
  /** False when the PR has more files than the listing returned. */
  filesComplete: boolean;
}

export interface TickInput {
  pr: PrFacts;
  checkRuns: CheckRun[];
  statuses: StatusEntry[];
  delta: MainDelta;
  approval: HeadApproval;
  /** The later of "label added" and "head committed": the clock for stall and timeout. */
  since: Date;
  now: Date;
}

export type Decision =
  | { action: "merge"; sha: string; why: string }
  | { action: "refresh"; sha: string; why: string }
  | { action: "wait"; why: string }
  | { action: "stall"; why: string }
  /** `halt`: eject this PR and stop the tick (a timeout: an outage may hold every PR). */
  | { action: "eject"; why: string; halt?: boolean };

const short = (sha: string) => sha.slice(0, 10);

// --- Crate units ------------------------------------------------------------------------

/** Every unit overlaps this one. */
export const EVERYTHING = "*";

/**
 * The unit a path belongs to: `crates/<name>`, or `crates/<parent>/<name>` under a
 * unit parent, EVERYTHING for an `always_refresh` path, and null outside `crates/`.
 */
export function unitOf(path: string, cfg: TrainConfig): string | null {
  if (cfg.alwaysRefresh.some((g) => pathMatcher(g).test(path))) return EVERYTHING;
  const parts = path.split("/");
  if (parts[0] !== "crates" || parts.length < 3) return null;
  const top = `crates/${parts[1]}`;
  if (cfg.unitParents.includes(top) && parts.length >= 4) return `${top}/${parts[2]}`;
  return top;
}

/** The units a set of changes touches, a rename's old path included. */
export function unitsOf(files: readonly FileChange[], cfg: TrainConfig): Map<string, string> {
  const units = new Map<string, string>();
  for (const f of files)
    for (const path of [f.filename, f.previous_filename]) {
      if (!path) continue;
      const unit = unitOf(path, cfg);
      if (unit && !units.has(unit)) units.set(unit, path);
    }
  return units;
}

export interface Staleness {
  refresh: boolean;
  why: string;
}

/** Whether main's changes since the head's merge base overlap the PR's. */
export function staleness(pr: PrFacts, delta: MainDelta, cfg: TrainConfig): Staleness {
  return overlap(pr.files, pr.filesComplete, delta, cfg, "the PR");
}

/** Whether main's changes in `delta` share a crate unit with `files`. */
function overlap(
  files: readonly FileChange[],
  filesComplete: boolean,
  delta: MainDelta,
  cfg: TrainConfig,
  who: string
): Staleness {
  if (delta.behindBy === 0) return { refresh: false, why: "contains main" };
  const behind = `${delta.behindBy} commit${delta.behindBy === 1 ? "" : "s"} behind main`;
  if (!delta.complete || !filesComplete)
    return { refresh: true, why: `${behind}, and a file listing was capped` };
  const mine = unitsOf(files, cfg);
  const theirs = unitsOf(delta.files, cfg);
  const mainAll = theirs.get(EVERYTHING);
  if (mainAll) return { refresh: true, why: `${behind}, and main changed ${mainAll}` };
  const prAll = mine.get(EVERYTHING);
  if (prAll) return { refresh: true, why: `${behind}, and ${who} changes ${prAll}` };
  const shared = [...mine.keys()].filter((u) => theirs.has(u)).sort();
  if (shared.length > 0)
    return { refresh: true, why: `${behind}, and main changed ${shared.join(", ")}` };
  return { refresh: false, why: `${behind}, no shared crate` };
}

// --- Required checks --------------------------------------------------------------------

export interface CheckReport {
  red: string[];
  waiting: string[];
  /** How many required checks and statuses are on the head at all. */
  present: number;
}

const PASS_OR_SKIP = new Set(["success", "skipped", "neutral"]);

/** Strip a `@ref` suffix the Actions API puts on a reusable workflow's path. */
const workflowFile = (path: string) => path.split("@")[0] ?? path;

/** The only trigger whose CI run judges a PR: a dispatch can skip jobs (`agentic_only`). */
const CI_EVENT = "pull_request";

/**
 * The check runs of ONE CI run: the newest `pull_request` run of an allowed workflow
 * file on this head, made by the configured app. A run another app, another workflow or
 * another trigger made (a `workflow_dispatch` that skipped the Rust jobs) proves nothing,
 * and neither does an older run superseded on the same head.
 */
export function trustedRuns(runs: readonly CheckRun[], cfg: TrainConfig): CheckRun[] {
  return newestSuite(runs, cfg, (w) => w.event === CI_EVENT);
}

/**
 * The check runs of the newest `push` run of an allowed workflow file on the candidate
 * branch, made by the configured app. The candidate's sha is unique to it, and the run
 * must be on that branch, so a run of the same commit pushed elsewhere does not count.
 */
export function candidateRuns(runs: readonly CheckRun[], cfg: TrainConfig): CheckRun[] {
  return newestSuite(runs, cfg, (w) => w.event === "push" && w.headBranch === cfg.candidateBranch);
}

function newestSuite(
  runs: readonly CheckRun[],
  cfg: TrainConfig,
  accept: (w: CheckWorkflow) => boolean
): CheckRun[] {
  const eligible = runs.filter(
    (r) =>
      r.app?.slug === cfg.checkApp &&
      !!r.workflow &&
      accept(r.workflow) &&
      cfg.checkWorkflows.includes(workflowFile(r.workflow.path))
  );
  let newest: CheckWorkflow | null = null;
  for (const r of eligible)
    if (r.workflow && (!newest || r.workflow.createdAt > newest.createdAt)) newest = r.workflow;
  // Every attempt in that suite is listed (`filter=all`, so a newer suite cannot hide
  // this one's runs); a re-run attempt replaces the earlier one of the same name.
  const latest = new Map<string, CheckRun>();
  for (const r of eligible)
    if (r.workflow?.suiteId === newest?.suiteId) {
      const seen = latest.get(r.name);
      if (!seen || (r.id ?? 0) > (seen.id ?? 0)) latest.set(r.name, r);
    }
  return [...latest.values()];
}

/**
 * The newest status per context that a trusted creator posted and whose `target_url`
 * names a run of an allowed workflow (review-gate.yaml); every other status is ignored.
 *
 * What this does not prove: any workflow run using GITHUB_TOKEN posts as
 * `github-actions[bot]`, and a target URL is just text, so a `pull_request` job running a
 * PR's own edited workflow with `statuses: write` could forge both. What closes that is
 * `headApproval`: a PR that edits `.github/workflows` or `scripts/review` needs an owner's
 * approval of its exact head, which the train derives from reviews, not statuses. Like
 * the review gate, this guards against mistakes, not against someone with write access
 * set on getting round it.
 */
export function trustedStatuses(
  statuses: readonly StatusEntry[],
  cfg: TrainConfig,
  defaultBranch: string
): StatusEntry[] {
  const out = new Map<string, StatusEntry>();
  for (const s of statuses) {
    if (out.has(s.context)) continue;
    const byCreator = !!s.creator && cfg.statusCreators.includes(s.creator.login);
    if (byCreator && s.run && fromDefaultBranchCopy(s.run, cfg, defaultBranch))
      out.set(s.context, s);
  }
  return [...out.values()];
}

/**
 * Whether a run is of an allowed workflow file AND ran the default branch's copy of it:
 * `workflow_run` runs the default branch's file (its head branch says so), and
 * `pull_request_target` the PR base's, which the train requires to be the default branch.
 * Any other event (a `pull_request` run of an edited copy) does not count.
 */
function fromDefaultBranchCopy(run: StatusRun, cfg: TrainConfig, defaultBranch: string): boolean {
  if (!cfg.statusWorkflows.includes(workflowFile(run.path))) return false;
  if (run.event === "workflow_run") return run.headBranch === defaultBranch;
  return run.event === "pull_request_target";
}

function judgeRuns(
  pattern: string,
  runs: readonly CheckRun[],
  allowSkip: boolean,
  report: CheckReport
): void {
  const re = nameMatcher(pattern);
  const matched = runs.filter((r) => re.test(r.name));
  if (matched.length === 0) {
    report.waiting.push(`${pattern} (not reported)`);
    return;
  }
  report.present += 1;
  for (const r of matched) {
    if (r.status !== "completed") report.waiting.push(r.name);
    else if (r.conclusion === "success") continue;
    else if (allowSkip && PASS_OR_SKIP.has(r.conclusion ?? "")) continue;
    else report.red.push(`${r.name}: ${r.conclusion ?? "no conclusion"}`);
  }
}

function judgeStatus(context: string, statuses: readonly StatusEntry[], report: CheckReport) {
  const s = statuses.find((x) => x.context === context);
  if (!s) {
    report.waiting.push(`${context} (not reported)`);
    return;
  }
  report.present += 1;
  if (s.state === "success") return;
  if (s.state === "pending") report.waiting.push(context);
  else report.red.push(`${context}: ${s.state}`);
}

/**
 * Whether the PR's files are all ones CI ignores, so no CI run is coming. Never for a
 * capped listing: a file past the cap may be code, so the PR needs full CI.
 */
export function ciSkipsPr(pr: Pick<PrFacts, "files" | "filesComplete">, cfg: TrainConfig): boolean {
  if (!pr.filesComplete) return false;
  const ignored = cfg.ciPathsIgnore.map(pathMatcher);
  return pr.files.length > 0 && pr.files.every((f) => ignored.some((re) => re.test(f.filename)));
}

/** The required checks and statuses on one head, counting only trusted ones. */
export function evaluateChecks(
  runs: readonly CheckRun[],
  statuses: readonly StatusEntry[],
  cfg: TrainConfig,
  ciRequired: boolean,
  defaultBranch = "main"
): CheckReport {
  const report: CheckReport = { red: [], waiting: [], present: 0 };
  const trusted = trustedRuns(runs, cfg);
  if (ciRequired) {
    for (const p of cfg.checks) judgeRuns(p, trusted, true, report);
    for (const p of cfg.mustSucceed) judgeRuns(p, trusted, false, report);
  }
  const statusSet = trustedStatuses(statuses, cfg, defaultBranch);
  for (const c of cfg.statuses) judgeStatus(c, statusSet, report);
  return report;
}

// --- High-risk approval, re-derived -----------------------------------------------------

/** A review as the REST listing gives it: the commit it was left on included. */
export interface HeadReview {
  state: string;
  user: { login: string; type?: string } | null;
  commit_id: string;
}

export interface ApprovalInput {
  files: readonly string[];
  reviews: readonly HeadReview[];
  author: string;
  headSha: string;
  rules: readonly OwnerRule[];
  highRisk: readonly RiskArea[];
}

/** Each reviewer's latest decisive review (an approval, a change request or a dismissal). */
function latestDecisive(reviews: readonly HeadReview[]): HeadReview[] {
  const latest = new Map<string, HeadReview>();
  for (const r of reviews)
    if (r.user && r.state !== "COMMENTED" && r.state !== "PENDING") latest.set(r.user.login, r);
  return [...latest.values()];
}

/**
 * `high-risk-approval`, computed by the train itself with the review gate's own rule
 * (`evaluateRisk`), but counting an approval only when it was left on this exact head.
 */
export function headApproval(input: ApprovalInput): HeadApproval {
  const latest = latestDecisive(input.reviews);
  const base = {
    files: input.files,
    author: input.author,
    rules: input.rules,
    highRisk: input.highRisk
  };
  const onHead = evaluateRisk({
    ...base,
    reviews: latest.filter((r) => r.commit_id === input.headSha)
  });
  if (onHead.areas.length === 0) return { state: "none", why: "no high-risk path" };
  if (onHead.state === "success") return { state: "approved", why: onHead.description };
  const anyHead = evaluateRisk({ ...base, reviews: latest });
  if (anyHead.state === "success")
    return {
      state: "stale",
      why: `an owner's approval of ${short(input.headSha)} (approved on an earlier head)`
    };
  return { state: "missing", why: onHead.description };
}

// --- The decision -----------------------------------------------------------------------

/** Why this PR cannot ride the train at all, or null. */
function ineligible(pr: PrFacts): string | null {
  if (pr.draft) return "the PR is a draft";
  if (pr.fromFork) return "the PR comes from a fork";
  if (pr.baseRef !== pr.defaultBranch)
    return `the PR targets ${pr.baseRef}, not ${pr.defaultBranch}`;
  if (pr.mergeableState === "dirty") return "the PR conflicts with main";
  return null;
}

function listed(names: readonly string[], max = 4): string {
  const head = names.slice(0, max).join("; ");
  return names.length > max ? `${head}; and ${names.length - max} more` : head;
}

export function decide(input: TickInput, cfg: TrainConfig): Decision {
  const { pr } = input;
  const bad = ineligible(pr);
  if (bad) return { action: "eject", why: bad };

  // A capped file listing could hide a HIGH_RISK path, so "touches none" cannot be known.
  if (!pr.filesComplete)
    return { action: "eject", why: "too many files to judge high risk; merge by hand" };
  const checks = evaluateChecks(
    input.checkRuns,
    input.statuses,
    cfg,
    !ciSkipsPr(pr, cfg),
    pr.defaultBranch
  );
  if (input.approval.state === "missing")
    checks.red.push(`high-risk approval: ${input.approval.why}`);
  if (input.approval.state === "stale") checks.waiting.push(input.approval.why);
  if (checks.red.length > 0)
    return {
      action: "eject",
      why: `required check failed on ${short(pr.headSha)}: ${listed(checks.red)}`
    };

  const stale = staleness(pr, input.delta, cfg);
  if (stale.refresh) return { action: "refresh", sha: pr.headSha, why: stale.why };

  const minutes = (input.now.getTime() - input.since.getTime()) / 60_000;
  if (checks.present === 0) {
    if (minutes >= cfg.stallMinutes)
      return {
        action: "stall",
        why: `no required check or status on ${short(pr.headSha)} after ${Math.floor(minutes)} minutes`
      };
    return { action: "wait", why: "no required check has reported yet" };
  }
  if (checks.waiting.length > 0) {
    if (minutes >= cfg.timeoutMinutes)
      return {
        action: "eject",
        why: `timed out after ${Math.floor(minutes)} minutes waiting for ${listed(checks.waiting)}`,
        halt: true
      };
    return { action: "wait", why: `waiting for ${listed(checks.waiting)}` };
  }
  if (pr.mergeableState === "unknown" || pr.mergeableState === "")
    return { action: "wait", why: "GitHub is still computing whether it merges cleanly" };
  return { action: "merge", sha: pr.headSha, why: `green on ${short(pr.headSha)}; ${stale.why}` };
}

// --- The candidate: main plus the PRs under test, on the train's own branch -------------
//
// The approach bors, Prow's Tide and gitea-mq take, kept to squash merges: the train
// builds main + PR (or main + several queued PRs) on `candidate_branch`, ci.yaml runs on
// that push, and when it is green the train squash-merges each PR in order, checking
// that each squash leaves main at the tree the candidate holds at that PR. A PR's own
// branch is never touched, so a stale PR keeps its head, its review and its approvals.
// A red candidate of several is halved and the first half tested again, as bors-ng
// bisects a batch, until one PR alone is red; that PR is ejected and the rest land.
//
// CI is judged on the candidate's tip only (each member's merge is a push, and the runs
// the earlier ones start are cancelled and never read). The states main passes through
// between the first and the last PR of a batch are never tested on their own, and main's push CI skips
// them too (`TESTED_TRAILER`): bors-ng and mergeloop make the same trade.

/** The workflow files: a PR that changes one rides only when `candidate_workflows` lists it. */
const WORKFLOW_FILES = pathMatcher(".github/workflows/**");

/**
 * Whether the train may test this PR on the candidate. Not one that changes a workflow
 * file outside `candidate_workflows`: CI on the candidate would run that PR's own edited
 * ci.yaml (or a workflow ci.yaml calls) under a push event. A listed file is one no push
 * to the candidate runs, so the App only carries the edit, and the PR reached the front
 * with an owner's approval of its exact head. update-branch, a merge of main into the
 * PR, still serves the rest. Not one CI never runs on (docs only) either: it gains nothing.
 */
export function canRide(pr: Pick<PrFacts, "files" | "filesComplete">, cfg: TrainConfig): boolean {
  const paths = pr.files.flatMap((f) =>
    f.previous_filename ? [f.filename, f.previous_filename] : [f.filename]
  );
  const unlisted = (p: string) => WORKFLOW_FILES.test(p) && !cfg.candidateWorkflows.includes(p);
  return !paths.some(unlisted) && !ciSkipsPr(pr, cfg);
}

/** A PR the train may put on the candidate: green on its own head, in queue order. */
export interface Rider {
  number: number;
  headSha: string;
  files: FileChange[];
}

/** A commit as the git data API gives it. */
export interface GitCommit {
  sha: string;
  tree: string;
  parents: string[];
  message: string;
  /** The committer date. */
  date: string;
}

/** A PR on the candidate: the merge commit that brought it in, and that commit's tree. */
export interface CandidateMember {
  number: number;
  headSha: string;
  sha: string;
  tree: string;
}

export interface Candidate {
  sha: string;
  /** The main commit it was built on. */
  base: string;
  /** Oldest first: the order they merge in. */
  members: CandidateMember[];
  builtAt: Date;
}

const MEMBER = /^merge-train: #(\d+) ([0-9a-f]{40})$/;

/**
 * The trailer the train puts in the body of a squash commit it lands from a green
 * candidate built on the same main: it names the candidate commit with the same tree.
 * ci.yaml's first job reads it on the push to main and, when that commit's tree is the
 * pushed tree, skips the rest of CI: that tree has been tested. Without the trailer (a
 * direct merge, a merge by hand, a candidate landed on a main that moved) main runs CI.
 */
export const TESTED_TRAILER = "Merge-Train-Tested";

export function testedTrailer(candidateCommit: string): string {
  return `${TESTED_TRAILER}: ${candidateCommit}`;
}

/** One of a PR's commits, from the PR commits listing. */
export interface PrCommit {
  message: string;
  authorName: string | null;
  authorEmail: string | null;
  /** The GitHub login of the commit's author, when GitHub matched one. */
  login: string | null;
}

/**
 * The squash body the train sends when it adds the tested trailer. GitHub's `commit_message`
 * replaces the whole default body, so the default is rebuilt first: each commit's message
 * as `* <message>`, blank-line separated (the repo's COMMIT_MESSAGES setting), then a
 * `Co-authored-by:` line for each other author not already credited, then the trailer,
 * last, which is the line ci.yaml reads. This follows GitHub's default rather than copying
 * it byte for byte: GitHub's own rules for co-author lines are not documented.
 */
export function squashBody(
  commits: readonly PrCommit[],
  prAuthor: string,
  candidateCommit: string
): string {
  const parts = commits.map((c) => `* ${c.message.trim()}`);
  const text = parts.join("\n\n");
  const credited = new Set(
    [...text.matchAll(/^co-authored-by:\s*(.+)$/gim)].map((m) => (m[1] ?? "").trim().toLowerCase())
  );
  const coAuthors: string[] = [];
  for (const c of commits) {
    if (!c.authorName || !c.authorEmail || c.login === prAuthor) continue;
    const who = `${c.authorName} <${c.authorEmail}>`;
    if (credited.has(who.toLowerCase())) continue;
    credited.add(who.toLowerCase());
    coAuthors.push(`Co-authored-by: ${who}`);
  }
  return [text, coAuthors.join("\n"), testedTrailer(candidateCommit)]
    .filter((x) => x !== "")
    .join("\n\n");
}

/** The message of the merge commit that adds a PR to the candidate; the train reads it back. */
export function memberMessage(n: number, headSha: string): string {
  return `merge-train: #${n} ${headSha}\n\nA merge result the merge train is testing. It never lands: the PR is squash-merged.`;
}

/** The PR a candidate commit merged in, or null when the commit is not one of the train's merges. */
export function memberOf(c: GitCommit): { number: number; headSha: string } | null {
  const m = MEMBER.exec(c.message.split("\n")[0] ?? "");
  if (!m?.[1] || !m[2] || c.parents.length !== 2 || c.parents[1] !== m[2]) return null;
  return { number: Number(m[1]), headSha: m[2] };
}

/**
 * The candidate, read back from its commits, newest first along first parents: each
 * commit whose message names a PR and whose second parent is that PR's head is a member,
 * and the first commit that is not one is the base. Null when there is no member.
 */
export function parseCandidate(chain: readonly GitCommit[]): Candidate | null {
  const members: CandidateMember[] = [];
  for (const c of chain) {
    const m = memberOf(c);
    if (m) {
      members.unshift({ ...m, sha: c.sha, tree: c.tree });
      continue;
    }
    const tip = chain[0];
    if (members.length === 0 || !tip) return null;
    return { sha: tip.sha, base: c.sha, members, builtAt: new Date(tip.date) };
  }
  return null;
}

export interface CandidateInput {
  /** The queue's next PRs that are green on their own heads and can ride, head first. */
  riders: readonly Rider[];
  candidate: Candidate | null;
  mainSha: string;
  /** Main's changes since the candidate's base; null when main has not moved. */
  mainDelta: MainDelta | null;
  /** Check runs on the candidate's tip. */
  checkRuns: readonly CheckRun[];
  now: Date;
}

export type CandidatePlan =
  | { action: "build"; riders: Rider[]; why: string }
  | { action: "wait"; why: string }
  /** `exact`: main is the candidate's base, so each squash must leave main at that PR's tree. */
  | { action: "land"; members: CandidateMember[]; exact: boolean; why: string }
  /** `halt`: eject and stop the tick (a timeout: an outage may hold every candidate). */
  | { action: "eject"; number: number; why: string; halt?: boolean };

const numbers = (xs: readonly { number: number }[]) => xs.map((x) => `#${x.number}`).join(", ");

/** Whether the candidate's members are the queue's next riders, in order, at their heads. */
function holdsQueueHead(c: Candidate, riders: readonly Rider[]): boolean {
  return (
    c.members.length <= riders.length &&
    c.members.every((m, i) => riders[i]?.number === m.number && riders[i]?.headSha === m.headSha)
  );
}

/**
 * Main moved under the candidate (a PR merged by hand): the crate rule decides, as it
 * does for a stale PR. Why the candidate must be tested again on new main, or null when
 * main's new commits share no unit with it and it can land as it is.
 */
function movedUnder(
  input: CandidateInput,
  c: Candidate,
  riders: readonly Rider[],
  cfg: TrainConfig
): string | null {
  const delta = input.mainDelta ?? { behindBy: 1, files: [], complete: false };
  const files = riders.slice(0, c.members.length).flatMap((r) => r.files);
  const moved = overlap(files, true, delta, cfg, "the candidate");
  return moved.refresh ? moved.why : null;
}

/** What to do with the candidate, given the queue's riders and the candidate's CI. */
export function planCandidate(input: CandidateInput, cfg: TrainConfig): CandidatePlan {
  const riders = input.riders.slice(0, cfg.batchMax);
  const build = (why: string, these = riders): CandidatePlan => ({
    action: "build",
    riders: these,
    why: `${why}; testing ${numbers(these)}`
  });
  const c = input.candidate;
  if (!c) return build("no candidate");
  if (!holdsQueueHead(c, riders))
    return build(`the candidate holds ${numbers(c.members)}, not the queue's next green PRs`);

  const exact = c.base === input.mainSha;
  const moved = exact ? null : movedUnder(input, c, riders, cfg);
  if (moved !== null) return build(`main moved under the candidate (${moved})`);

  const report: CheckReport = { red: [], waiting: [], present: 0 };
  const runs = candidateRuns(input.checkRuns, cfg);
  for (const p of cfg.checks) judgeRuns(p, runs, true, report);
  for (const p of cfg.mustSucceed) judgeRuns(p, runs, false, report);
  const at = short(c.sha);

  // A red candidate, or one still unfinished past the timeout, is narrowed: halved and the
  // first half tested again, down to one PR, which is ejected. A combination that hangs CI
  // therefore cannot hold the queue forever, and an outage ejects at most one PR per
  // timeout, as the head's own timeout does.
  const narrow = (failed: string, single: string, halt: boolean): CandidatePlan => {
    const [only] = c.members;
    if (c.members.length === 1 && only)
      return { action: "eject", number: only.number, why: single, halt };
    const half = riders.slice(0, Math.ceil(c.members.length / 2));
    return build(failed, half);
  };
  // A cancelled run is red like a failed one. Every merge onto the candidate is a push and
  // ci.yaml cancels the older run of the branch, so a batch whose tip run lost that race
  // is halved, which is bounded; a candidate of one is a single push, so no PR is ejected
  // by the race alone. A job past its `timeout-minutes` can end cancelled too.
  if (report.red.length > 0)
    return narrow(
      `CI failed on candidate ${at} (${numbers(c.members)}): ${listed(report.red)}`,
      `CI failed on main merged with it (candidate ${at}): ${listed(report.red)}`,
      false
    );
  const minutes = (input.now.getTime() - c.builtAt.getTime()) / 60_000;
  // No CI on the candidate at all (a lost webhook, a run GitHub never started): no PR is
  // to blame, so none is ejected. Building it again makes a new commit and a new push, so
  // CI gets another chance; the clock restarts with it, so an outage rebuilds at most once
  // per `stall_minutes`.
  if (report.present === 0) {
    if (minutes >= cfg.stallMinutes)
      return build(
        `no CI run on candidate ${at} after ${Math.floor(minutes)} minutes; building it again`,
        riders.slice(0, c.members.length)
      );
    return { action: "wait", why: `CI on candidate ${at} has not reported yet` };
  }
  if (report.waiting.length > 0) {
    if (minutes >= cfg.timeoutMinutes) {
      const late = `CI on candidate ${at} unfinished after ${Math.floor(minutes)} minutes, waiting for ${listed(report.waiting)}`;
      return narrow(`${late} (${numbers(c.members)})`, `timed out: ${late}`, true);
    }
    return { action: "wait", why: `candidate ${at} waiting for ${listed(report.waiting)}` };
  }
  return {
    action: "land",
    members: c.members,
    exact,
    why: `green on candidate ${at} (${numbers(c.members)})${exact ? "" : "; main's new commits share no crate with it"}`
  };
}

// --- The queue --------------------------------------------------------------------------

export interface LabelEvent {
  event: string;
  label?: { name: string };
  actor?: { login: string; type: string } | null;
  created_at: string;
}

/** When a person last added the label, or null when the last add was not a person's. */
export function labeledByPerson(events: readonly LabelEvent[], label: string): Date | null {
  const adds = events.filter((e) => e.event === "labeled" && e.label?.name === label);
  const last = adds.at(-1);
  if (last?.actor?.type !== "User") return null;
  return new Date(last.created_at);
}

/** The queue, oldest label first; ties by PR number. */
export function order<T extends { number: number; labeledAt: Date }>(prs: readonly T[]): T[] {
  return [...prs].sort(
    (a, b) => a.labeledAt.getTime() - b.labeledAt.getTime() || a.number - b.number
  );
}

export interface DepartureMerge {
  merged_at: string | null;
  merged_by: { login: string } | null;
}

export interface DepartureComment {
  body?: string;
  created_at: string;
  user: { login: string } | null;
}

/**
 * When a PR last left the train: the newest merge BY the train App, or eject comment
 * the App posted. Anyone can write the marker and anyone can close a PR, so neither
 * counts unless the App's own login did it; with no login known, nothing does.
 */
export function lastDeparture(input: {
  botLogin: string;
  merges: readonly DepartureMerge[];
  comments: readonly DepartureComment[];
}): Date | null {
  const { botLogin } = input;
  const times = [
    ...input.merges
      .filter((m) => m.merged_at && m.merged_by?.login === botLogin)
      .map((m) => m.merged_at as string),
    ...input.comments
      .filter((c) => c.user?.login === botLogin && c.body?.startsWith(COMMENT_MARKER))
      .map((c) => c.created_at)
  ].map((at) => new Date(at).getTime());
  return times.length ? new Date(Math.max(...times)) : null;
}

/** The one comment the train writes when it takes a PR off the train. */
export const COMMENT_MARKER = "<!-- merge-train -->";

export function ejectComment(label: string, why: string, sha: string, runUrl?: string): string {
  const run = runUrl ? ` ([run](${runUrl}))` : "";
  return `${COMMENT_MARKER}\nMerge train: took \`${label}\` off at ${short(sha)}: ${why}.${run} Fix it, then add the label again.`;
}
