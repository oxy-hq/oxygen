// The two merge signals: `review-gate` (the automated review's verdict) and
// `high-risk-approval` (a person signed off on the short list of risky paths).

import type { RiskArea } from "../config.ts";
import type { OwnerRule } from "./codeowners.ts";
import { ownersFor } from "./codeowners.ts";
import { matchesAny } from "./globs.ts";
import type { CommitStatus, PrReview, ReviewState, Verdict } from "./types.ts";

const cap = (s: string): string => s.slice(0, 140); // GitHub truncates status descriptions

export interface GateInput {
  state: ReviewState | null;
  headSha: string;
  labels: readonly string[];
  draft: boolean;
  overrideLabel: string;
  /** The verdicts that pass (config.GATE_VERDICTS_PASS). The policy lives there, not here. */
  passingVerdicts: readonly Verdict[];
  reviewJobFailed?: boolean;
  /**
   * Set for the release app's own release PR (RELEASE_AUTOMATION): "bump" when its diff
   * is the pure version bump, "other" when it is not. claude-review.yaml does not run for
   * the app's pushes, so "other" with no review of the head must not read as waiting.
   */
  release?: "bump" | "other" | undefined;
}

/**
 * `review-gate` for the PR's current head, as four small decisions so the whole rule fits
 * on a screen: nothing to gate yet (draft, release bump), no review of this head
 * (`beforeReview`), a review that did not finish, and the verdict.
 */
export function evaluateGate(input: GateInput): CommitStatus {
  const { state, headSha, draft, release, passingVerdicts } = input;
  if (draft) return passes("Draft: not gated");
  if (release === "bump") return passes("Not reviewed: a version bump the release app opened");
  const g: Override = {
    applied: input.labels.includes(input.overrideLabel),
    label: input.overrideLabel
  };
  if (!state || state.head !== headSha) return beforeReview(input, g);
  if (state.status === "incomplete")
    return held(
      g,
      "The review did not finish",
      "Re-run it, or a maintainer applies review-override"
    );
  // Before the verdict: a review that was skipped has no verdict to hold against the PR.
  if (state.status === "skipped") return passes(`Not reviewed: ${state.reason ?? "skipped"}`);
  const verdict = state.verdict ?? "LGTM";
  if (!passingVerdicts.includes(verdict))
    return held(g, summarize(verdict, state), "Fix, dispute in the thread, or review-override");
  // A partial review reached a passing verdict with a pass missing, so it says less than a
  // whole one; the comment names the failed pass. Not a gate: the verdict is what is gated.
  return passes(`${verdict}${state.status === "partial" ? " (partial review)" : ""}`);
}

/** Whether the override label is on the PR, and its name for the description. */
interface Override {
  applied: boolean;
  label: string;
}

const passes = (description: string): CommitStatus => ({
  state: "success",
  description: cap(description)
});

/**
 * A reason the PR is held, which the override label turns into a pass. `summary` says what
 * is wrong and `advice` what to do about it; only the failure carries the advice.
 */
const held = (g: Override, summary: string, advice: string): CommitStatus =>
  g.applied
    ? passes(`Overridden by ${g.label} (${summary})`)
    : { state: "failure", description: cap(`${summary}. ${advice}`) };

/**
 * No review state for this head. Waiting is the normal answer, but not when the review
 * already died before posting (`reviewJobFailed`), and not for a release PR that is not a
 * pure bump: claude-review.yaml does not run for the app's pushes, so nothing is coming.
 */
function beforeReview(
  { headSha, release, reviewJobFailed = false }: GateInput,
  g: Override
): CommitStatus {
  if (reviewJobFailed)
    return held(g, "The review job failed before it posted a verdict", "Re-run it");
  if (release === "other")
    return held(
      g,
      "Not a pure version bump, so it needs a review",
      "If none is running, close and reopen the PR"
    );
  if (g.applied) return passes(`Overridden by ${g.label}; this push has no finished review`);
  return { state: "pending", description: cap(`Waiting for the review of ${headSha.slice(0, 9)}`) };
}

/** The verdict plus the open findings to act on, worst severity first, at most 12 of them. */
function summarize(verdict: Verdict, state: ReviewState): string {
  const rank = (s: string) => (s === "blocking" ? 0 : s === "should_fix" ? 1 : 2);
  const ids = state.findings
    .filter((f) => f.status === "open")
    .sort((a, b) => rank(a.severity) - rank(b.severity))
    .map((f) => f.id)
    .slice(0, 12);
  return ids.length ? `${verdict}: ${ids.join(", ")}` : verdict;
}

/** The latest review state per reviewer, as GitHub counts approvals. */
export function latestReviews(reviews: readonly PrReview[]): Map<string, string> {
  const latest = new Map<string, string>();
  for (const r of reviews) {
    if (!r.user || r.state === "COMMENTED" || r.state === "PENDING") continue;
    latest.set(r.user.login, r.state);
  }
  return latest;
}

export interface RiskInput {
  files: readonly string[];
  reviews: readonly PrReview[];
  author: string;
  rules: readonly OwnerRule[];
  highRisk: readonly RiskArea[];
}

/** A HIGH_RISK area a PR touches: why it needs a person, and the files that put it there. */
export interface TouchedArea {
  id: string;
  reason: string;
  files: string[];
}

/** One touched area as the gate judged it. No `owners` means anyone but the author. */
export interface AreaVerdict extends TouchedArea {
  owners: string[];
  approvedBy: string | null;
}

/** The HIGH_RISK areas `files` touch, in config order, each with its reason. */
export function touchedAreas(
  files: readonly string[],
  highRisk: readonly RiskArea[]
): TouchedArea[] {
  const unique = [...new Set(files)];
  return highRisk.flatMap((area) => {
    const hit = unique.filter((path) => matchesAny(path, area.paths));
    return hit.length ? [{ id: area.id, reason: area.reason, files: hit }] : [];
  });
}

const whoCan = (a: AreaVerdict): string =>
  a.owners.length ? a.owners.join(" or ") : "anyone but the author";

/** `high-risk-approval`: a non-author approval from an owner of a risky path touched. */
export function evaluateRisk({
  files,
  reviews,
  author,
  rules,
  highRisk
}: RiskInput): CommitStatus & { areas: AreaVerdict[] } {
  const approvers = [...latestReviews(reviews)]
    .filter(([who, s]) => s === "APPROVED" && who !== author)
    .map(([who]) => who);
  const areas = touchedAreas(files, highRisk).map((area): AreaVerdict => {
    // Teams (`org/team`) are not resolved to members, so only named people count.
    const owners = [
      ...new Set(
        area.files.flatMap((path) => ownersFor(path, rules)).filter((o) => !o.includes("/"))
      )
    ];
    const approvedBy = approvers.find((who) => !owners.length || owners.includes(who)) ?? null;
    return { ...area, owners, approvedBy };
  });
  if (!areas.length)
    return { state: "success", description: "No high-risk paths touched", areas: [] };
  const ids = areas.map((a) => a.id).join(", ");
  const missing = areas.filter((a) => !a.approvedBy);
  if (!missing.length) return { state: "success", description: cap(`Approved for ${ids}`), areas };
  // With each reason when that fits the description; without, when it does not.
  const needs = (why: boolean) =>
    `Needs an approval: ${missing.map((a) => `${a.id}${why ? `, ${a.reason}` : ""} (${whoCan(a)})`).join("; ")}`;
  const long = needs(true);
  return { state: "failure", description: cap(long.length <= 140 ? long : needs(false)), areas };
}

/**
 * `high-risk-approval` as the review gate posts it: a recommendation, never a failure. A
 * PR that touches a HIGH_RISK path with no owner's approval still gets a green status,
 * whose description says an approval is recommended and from whom. `evaluateRisk` keeps
 * its strict answer because the merge train reads it (`headApproval` in train.ts): the
 * train still merges a high-risk change by itself only after an owner approved its head.
 */
export function advisoryRisk(risk: CommitStatus): CommitStatus {
  if (risk.state !== "failure") return { state: risk.state, description: risk.description };
  const advice = risk.description.replace(/^Needs an approval/, "Recommended, not required");
  return { state: "success", description: cap(advice) };
}

const MAX_FILES = 5;

/** Up to MAX_FILES paths as code, then how many more. */
function fileList(files: readonly string[]): string {
  const shown = files.slice(0, MAX_FILES).map((f) => `\`${f}\``);
  const more = files.length - shown.length;
  return more > 0 ? `${shown.join(", ")} and ${more} more` : shown.join(", ");
}

/**
 * The gate run's step summary, behind the status's Details link: one line per area with
 * its reason, who approved or can, and its files. Owners carry no `@`, so a re-run pings
 * nobody.
 */
export function riskReport(areas: readonly AreaVerdict[]): string {
  const line = (a: AreaVerdict) =>
    `- **${a.id}** (${a.reason}): ${a.approvedBy ? `approved by ${a.approvedBy}` : `needs ${whoCan(a)}`} · ${fileList(a.files)}`;
  return ["### high-risk-approval", "", ...areas.map(line), ""].join("\n");
}
