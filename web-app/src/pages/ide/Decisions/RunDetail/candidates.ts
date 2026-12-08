import type {
  ConstraintViolation,
  DecisionCandidate,
  DecisionScore,
  MetricDiff
} from "@/types/decision";

export const baselineOf = (cs: DecisionCandidate[]) =>
  cs.find((c) => c.role === "baseline") ?? null;

/** An optimize's best: the first `top` (they are stored best first). */
export const bestOf = (cs: DecisionCandidate[]) => cs.find((c) => c.role === "top") ?? null;

/** Every parameter any candidate sets, in first-seen order. */
export function parameterNames(cs: DecisionCandidate[]): string[] {
  const out: string[] = [];
  for (const c of cs) for (const k of Object.keys(c.parameters)) if (!out.includes(k)) out.push(k);
  return out;
}

/** Every metric any candidate compares against the baseline, in first-seen order. */
export function comparedMetrics(cs: DecisionCandidate[]): string[] {
  const out: string[] = [];
  for (const c of cs)
    for (const d of c.vs_baseline ?? []) if (!out.includes(d.metric)) out.push(d.metric);
  return out;
}

export const diffFor = (c: DecisionCandidate, metric: string): MetricDiff | undefined =>
  c.vs_baseline?.find((d) => d.metric === metric);

const ROLE_LABELS: Record<string, string> = {
  baseline: "Live",
  top: "Top",
  evaluated: "Evaluated",
  infeasible: "Infeasible"
};

export const roleLabel = (role: string | null) => (role ? (ROLE_LABELS[role] ?? role) : "—");

/**
 * The constraints a candidate broke only on the holdout, the reason it was demoted to
 * `infeasible` while its in-sample score stayed feasible. Empty otherwise, and on an old
 * run's score, which records no holdout.
 */
export const holdoutBreaks = (score: DecisionScore | null): ConstraintViolation[] =>
  (score?.holdout_infeasible && score.holdout?.violations) || [];
