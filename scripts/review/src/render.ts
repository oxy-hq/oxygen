// The words a PR author reads. One summary comment, edited in place; inline comments
// for findings worth interrupting someone for.

import type { TouchedArea } from "./gate.ts";
import { isClosed } from "./state.ts";
import { longestTickRun } from "./text.ts";
import type {
  ChecklistPick,
  CostBasis,
  Finding,
  LensPick,
  Mode,
  Possible,
  ProofRounds,
  ReviewState,
  RoadmapJudgement,
  Severity,
  Skipped
} from "./types.ts";

const LIMIT = 60_000;
const SEVERITY_LABEL: Record<Severity, string> = {
  blocking: "blocking",
  should_fix: "should fix",
  nit: "nit"
};
const SEVERITY_ORDER: readonly Severity[] = ["blocking", "should_fix", "nit"];

/**
 * A pass whose spend the SDK could not price, said so where it matters. `maxBudgetUsd` is
 * enforced on that figure, so a pass pointed at a provider the SDK has no price for stops
 * on a cap that belongs to another model: the pass looks like a model that ran out of ideas.
 */
const unpriced = (p: { costBasis?: CostBasis }): string =>
  p.costBasis === "unknown"
    ? ". Its spend was priced from no price table, so the cap it ran into is not its real" +
      " spend -- raise that pass's `REVIEW_*_BUDGET_USD` before reading anything into this"
    : "";

/** What the summary says besides the state: how this round ran. */
export interface SummaryView {
  cost: number;
  ms: number;
  mode?: Mode;
  since?: string | null;
  lenses?: readonly LensPick[];
  skippedLenses?: readonly Skipped[];
  failedPasses?: readonly { name: string; subtype: string; costBasis?: CostBasis }[];
  notReviewed?: readonly string[];
  warnings?: string[];
  ignored?: readonly string[];
  large?: boolean;
  size?: { files: number; lines: number };
  largeLimit?: number;
  dropped?: readonly unknown[];
  closedNow?: readonly Finding[];
  runUrl?: string;
  reason?: string | null;
  carriedFrom?: string | null;
  /** HIGH_RISK areas the PR touches, so the summary says why it needs a person. */
  highRisk?: readonly TouchedArea[];
  /** Incident-checklist items the general pass was given, and ids past the cap. */
  checklist?: readonly ChecklistPick[];
  droppedChecklist?: readonly string[];
  /** STEP_BACK_ROUNDS: from this many rounds that each added findings, ask for a step back. */
  stepBackAfter?: number;
  /** Proof runs this round made (round.ts); absent when none did, so the Coverage line is too. */
  proofs?: ProofRounds;
  /** Why proofs were on but not run this round, in a few words (the budget did not fit them). */
  proofNote?: string;
}

/**
 * When review after review keeps finding new problems, patching each line as it is
 * flagged is not converging: say so once the last `after` reviews in a row, this one
 * included, each added findings. A round that ran no model (a push that changed no PR
 * file, a skipped review) neither counts nor breaks the run. Empty otherwise.
 */
export function convergenceNote(state: ReviewState, after: number | undefined): string {
  if (!after) return "";
  const ran = state.rounds.filter((r) => r.cost > 0);
  let run = 0;
  for (let i = ran.length - 1; i >= 0 && ran[i]?.added.length; i--) run++;
  if (run < after) return "";
  return [
    "",
    `> **The last ${run} reviews of this PR each found something new.** Fixing each`,
    "> line as it is flagged is not converging. Step back: is there a class of bug behind these",
    "> findings, or a simpler approach? Fix every instance at once, or ask a person to look at the design.",
    ""
  ].join("\n");
}

const sha = (s: string | null | undefined): string => `\`${(s ?? "").slice(0, 9)}\``;
const where = (f: Pick<Finding, "file" | "line" | "end_line">): string =>
  `\`${f.file}:${f.line}${f.end_line ? `-${f.end_line}` : ""}\``;
const oneLine = (s: string | null | undefined): string =>
  (s ?? "").replace(/\s+/g, " ").replace(/\|/g, "\\|").trim();

function money(n: number): string {
  return `$${(Math.round(n * 100) / 100).toFixed(2)}`;
}

function duration(ms: number): string {
  const s = Math.round(ms / 1000);
  return s >= 60 ? `${Math.floor(s / 60)}m${String(s % 60).padStart(2, "0")}s` : `${s}s`;
}

function headline(state: ReviewState, view: SummaryView): string {
  const at = sha(state.head);
  if (state.status === "incomplete") return `### The automated review did not finish · ${at}`;
  if (state.status === "skipped") return `### Not reviewed · ${at}`;
  const partial = state.status === "partial" ? " (partial, see Coverage)" : "";
  const carried = view.carriedFrom ? ` · no PR file changed since ${sha(view.carriedFrom)}` : "";
  return `### Review: **${state.verdict ?? "LGTM"}**${partial} · ${at}${carried}`;
}

function roadmapWord(j: RoadmapJudgement): string {
  if (j.behaviour === "unchanged") return "roadmap: no behaviour change";
  return `roadmap: behaviour changes, line ${j.line && j.line !== "new" ? `\`${j.line}\`` : "new"}`;
}

function counts(state: ReviewState, open: readonly Finding[], view: SummaryView): string {
  const parts: string[] = [];
  for (const s of SEVERITY_ORDER) {
    const n = open.filter((f) => f.severity === s).length;
    if (n) parts.push(`${n} ${SEVERITY_LABEL[s]}`);
  }
  if (!parts.length) parts.push("no open findings");
  if (view.closedNow?.length) parts.push(`${view.closedNow.length} closed by this push`);
  if (state.roadmap) parts.push(roadmapWord(state.roadmap));
  if (view.lenses?.length) parts.push(`lenses: ${view.lenses.map((l) => l.id).join(", ")}`);
  return parts.join(" · ");
}

function table(open: readonly Finding[]): string {
  if (!open.length) return "";
  const rows = open.map(
    (f) => `| **${f.id}** | ${SEVERITY_LABEL[f.severity]} | ${oneLine(f.title)} | ${where(f)} |`
  );
  return ["| | Severity | Finding | Where |", "|---|---|---|---|", ...rows].join("\n");
}

function details(f: Finding, withBody: boolean): string {
  const meta = [`found by ${f.sources.join(", ") || f.lens}`, `confidence ${f.confidence}`];
  if (f.rule) meta.push(`rule: ${oneLine(f.rule)}`);
  const body = withBody
    ? [f.reasoning ?? "", f.fix ? `**Fix:** ${f.fix}` : ""].filter(Boolean).join("\n\n")
    : "";
  return [
    `<details><summary><b>${f.id}</b> · ${SEVERITY_LABEL[f.severity]} · ${f.category}: ${oneLine(f.title)}</summary>`,
    "",
    body,
    "",
    `<sub>${meta.join(" · ")}</sub>`,
    "</details>"
  ].join("\n");
}

/** One line: which high-risk areas the PR touches, and why each needs a person. */
function riskSection(areas: readonly TouchedArea[] | undefined): string {
  if (!areas?.length) return "";
  const list = areas.map((a) => `**${a.id}** (${oneLine(a.reason)})`).join(" · ");
  return `High-risk, a person must approve: ${list}\n`;
}

function closedSection(state: ReviewState): string {
  const closed = state.findings.filter((f) => isClosed(f.status));
  if (!closed.length) return "";
  const lines = closed.map(
    (f) =>
      `- ~~**${f.id}** ${oneLine(f.title)}~~ (${f.status} in ${sha(f.closed)}${f.why ? `: ${oneLine(f.why)}` : ""})`
  );
  return [`<details><summary>Closed (${closed.length})</summary>`, "", ...lines, "</details>"].join(
    "\n"
  );
}

function possibleSection(possible: readonly Possible[]): string {
  if (!possible.length) return "";
  const lines = possible.map(
    (p) =>
      `- ${SEVERITY_LABEL[p.severity]} · ${oneLine(p.title)} (${where({ ...p, end_line: null })}): ${oneLine(p.why)}`
  );
  return [
    `<details><summary>Possible issues the verifier could not confirm (${possible.length})</summary>`,
    "",
    "Not counted in the verdict. Worth a look if the area is yours.",
    "",
    ...lines,
    "</details>"
  ].join("\n");
}

const OUTCOME_WORDS: readonly [keyof NonNullable<ProofRounds["outcomes"]>, string][] = [
  ["reproduced", "reproduced"],
  ["inconclusive", "inconclusive"],
  ["not_reproduced", "not reproduced"],
  ["skipped", "skipped"]
];

/** "Proof runs: 3 (1 reproduced, 1 inconclusive, 1 skipped)"; only outcomes that happened. */
function proofLine(p: ProofRounds): string {
  const parts = OUTCOME_WORDS.flatMap(([k, word]) =>
    p.outcomes[k] ? [`${p.outcomes[k]} ${word}`] : []
  );
  return `- Proof runs: ${p.runs}${parts.length ? ` (${parts.join(", ")})` : ""}`;
}

/** The Coverage lines about proofs: what ran, or why none did. Empty when proofs were off. */
function proofLines(view: SummaryView): string[] {
  return [
    ...(view.proofs ? [proofLine(view.proofs)] : []),
    ...(view.proofNote ? [`- Proof runs not run: ${oneLine(view.proofNote)}`] : [])
  ];
}

function coverageSection(view: SummaryView, roadmap: RoadmapJudgement | undefined): string {
  const lines: string[] = [];
  if (roadmap)
    lines.push(
      `- Roadmap: ${roadmap.behaviour === "changed" ? "behaviour changes" : "no behaviour change"}${roadmap.reason ? `: ${oneLine(roadmap.reason)}` : ""}`
    );
  lines.push(
    `- Mode: ${view.mode === "incremental" ? `incremental, files changed since ${sha(view.since)}` : "full PR diff"}`
  );
  for (const l of view.lenses ?? []) lines.push(`- Lens **${l.id}**: ${l.reason}`);
  for (const l of view.skippedLenses ?? []) lines.push(`- Lens **${l.id}** not run: ${l.reason}`);
  if (view.checklist?.length)
    lines.push(
      `- Incident checklist: ${view.checklist.map((c) => `\`${c.id}\``).join(", ")} (\`scripts/review/checklist.ts\`)`
    );
  if (view.droppedChecklist?.length)
    lines.push(`- Checklist items past the cap, not asked: ${view.droppedChecklist.join(", ")}`);
  for (const p of view.failedPasses ?? [])
    lines.push(
      `- Pass **${p.name}** did not finish (${p.subtype}); its findings are missing${unpriced(p)}`
    );
  for (const n of view.notReviewed ?? []) lines.push(`- Not reviewed: ${oneLine(n)}`);
  for (const w of view.warnings ?? []) lines.push(`- **Could not finish posting:** ${oneLine(w)}`);
  if (view.ignored?.length)
    lines.push(`- Skipped as lockfile, generated or binary: ${view.ignored.length} file(s)`);
  if (view.large && view.size)
    lines.push(
      `- ${view.size.lines} changed lines: past ${view.largeLimit ?? 1000}, a review reads less of each part. Stacking it (\`gh-stack\` skill) gets each part read.`
    );
  if (view.dropped?.length)
    lines.push(
      `- Filtered before posting: ${view.dropped.length} (low confidence, suppressed category, nit cap, or rejected by the verifier)`
    );
  lines.push(...proofLines(view));
  return ["<details><summary>Coverage</summary>", "", ...lines, "</details>"].join("\n");
}

function footer(view: SummaryView): string {
  const how =
    "Fix a finding and push. If one is wrong, reply in its thread (or `F2: <why>` on the PR); the next push re-checks it. " +
    "A Blocking or unfinished review fails `review-gate`; a maintainer can apply the `review-override` label.";
  const run = view.runUrl ? ` · [run](${view.runUrl})` : "";
  return `<sub>${how} · ${money(view.cost)} · ${duration(view.ms)}${run}</sub>`;
}

function incompleteBody(view: SummaryView): string {
  return [
    `**This push has not had a complete review.** ${view.reason ?? ""}`,
    "",
    "**What to do:** re-run the `claude-review` job, or push again. A change that keeps stopping at the spending cap is too large for one automated review: split it, or ask a person to review it."
  ].join("\n");
}

/** The whole summary comment, state included. Drops finding bodies if it would not fit. */
export function renderSummary(
  state: ReviewState,
  view: SummaryView,
  { marker, stateBlock }: { marker: string; stateBlock: string }
): string {
  const open = state.findings.filter((f) => !isClosed(f.status));
  const build = (withBody: boolean) =>
    [
      marker,
      headline(state, view),
      "",
      state.status === "incomplete" ? incompleteBody(view) : counts(state, open, view),
      state.status === "skipped" ? `\n${view.reason ?? ""}` : "",
      convergenceNote(state, view.stepBackAfter),
      "",
      table(open),
      "",
      ...open.map((f) => details(f, withBody)),
      riskSection(view.highRisk),
      closedSection(state),
      possibleSection(state.possible),
      coverageSection(view, state.roadmap),
      "",
      footer(view),
      stateBlock
    ].join("\n");
  const full = build(true);
  return full.length <= LIMIT ? full : build(false);
}

/**
 * A GitHub suggestion block for `text`. The fence is longer than any backtick run in it,
 * so a ``` line in the replacement (a Markdown doc, a doc comment's example) cannot close
 * the block early and have a one-click commit drop the rest of the span. normalizeFinding
 * declines such suggestions today; this does not rely on it.
 */
export function suggestionBlock(text: string): string {
  const fence = "`".repeat(Math.max(3, longestTickRun(text) + 1));
  return `${fence}suggestion\n${text}\n${fence}`;
}

const LANG: Record<string, string> = { rs: "rust", ts: "ts", tsx: "tsx" };

/**
 * The test that reproduced a finding, folded, with where it goes and the command that ran it.
 * The fence is longer than any backtick run in the test, as `suggestionBlock`'s is.
 */
function proofBlock(f: Finding): string {
  const p = f.proof;
  if (p?.outcome !== "reproduced" || !p.test.content) return "";
  const fence = "`".repeat(Math.max(3, longestTickRun(p.test.content) + 1));
  const where = p.check.kind === "rust_unit" ? "appended to" : "a new file,";
  const lang = LANG[p.test.path.split(".").pop() ?? ""] ?? "";
  return [
    "<details><summary>Reproducing test</summary>",
    "",
    `Failed as predicted in a disposable sandbox on this head. The test, ${where} \`${p.test.path}\`:`,
    "",
    `${fence}${lang}\n${p.test.content.replace(/\s+$/, "")}\n${fence}`,
    "",
    `Ran: \`${p.command}\``,
    "</details>"
  ].join("\n");
}

/**
 * The body of one inline review comment. With `suggest`, the finding's suggestion goes in
 * as a GitHub suggestion block: the comment must span exactly the lines it replaces.
 */
export function renderInline(
  f: Finding,
  { suggest = false, proof = false }: { suggest?: boolean; proof?: boolean } = {}
): string {
  const block = suggest && f.suggestion !== undefined ? suggestionBlock(f.suggestion) : "";
  // Only `promote` mode posts a test; `observe` keeps it in the state and says nothing here.
  const test = proof ? proofBlock(f) : "";
  return [
    `**${f.id} · ${SEVERITY_LABEL[f.severity]} · ${f.category}**: ${f.title}`,
    "",
    f.reasoning ?? "",
    "",
    f.fix ? `**Fix:** ${f.fix}` : "",
    "",
    block,
    "",
    test,
    "",
    block
      ? "<sub>Commit the suggestion, or push your own fix. Wrong? Reply here with why: the next push re-checks it.</sub>"
      : "<sub>Wrong? Reply here with why: the next push re-checks it.</sub>",
    `<!-- oxy-review:finding ${f.id} -->`
  ]
    .filter((s, i, all) => !(s === "" && all[i - 1] === ""))
    .join("\n");
}
