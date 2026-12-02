import type { DesignFormValues } from "@/pages/ide/Experiments/components/DesignDialog/designForm";
import type { DecisionCandidate, DecisionRunView, MetricDiff } from "@/types/decision";
import type { DecisionPrediction, ExperimentListItem } from "@/types/experiment";
import { changedParameters, formatNumber, formatSigned, intervalOf } from "../format";

/**
 * What a run's metric total sums over: how many units (entities) and periods (horizon
 * steps), and, when the run says, what one unit and one period are.
 */
export interface RunCounts {
  units: number;
  periods: number;
  unit?: string;
  period?: string;
}

/**
 * An entity key as people say it: `bmg_skus.sku` → `sku` (a view's member is named by its
 * dimension), `store_id` → `store`, `product_family` → `product family`.
 */
function entityName(key: string): string {
  const name = (key.split(".").pop() ?? key).replace(/_id$/i, "").replace(/_/g, " ").trim();
  return name || key;
}

function plural(word: string, n: number): string {
  if (n === 1) return word;
  return /[^aeiou]y$/i.test(word) ? `${word.slice(0, -1)}ies` : `${word}s`;
}

/** The counts the run simulated, or `null` when it cannot say (an older run, a narrowed caller). */
export function countsOf(run: DecisionRunView["run"]): RunCounts | null {
  const span = run.span;
  if (!span || span.entities === null || span.entities <= 0 || span.periods <= 0) return null;
  return {
    units: span.entities,
    periods: span.periods,
    unit: entityName(span.entity_key),
    period: span.step
  };
}

/** `sku-day`, or `unit-period` when the run does not name them. */
export function unitPeriodLabel(c: Pick<RunCounts, "unit" | "period">): string {
  return `${c.unit ?? "unit"}-${c.period ?? "period"}`;
}

/** "+42,560 over 40 skus × 28 days = +38 per sku-day". */
export function conversionLine(diff: MetricDiff, c: RunCounts): string | null {
  const p = perUnitPeriod(diff, c.units, c.periods);
  if (!p || diff.mean_diff === null) return null;
  const units = `${formatNumber(c.units)} ${plural(c.unit ?? "unit", c.units)}`;
  const periods = `${formatNumber(c.periods)} ${plural(c.period ?? "period", c.periods)}`;
  return `${formatSigned(diff.mean_diff)} over ${units} × ${periods} = ${formatSigned(p.predicted)} per ${unitPeriodLabel(c)}`;
}

/**
 * A decision metric is a per-scenario total, summed over every entity and every
 * step of the horizon. An experiment reads its effect per unit-period (per
 * unit-day at day grain). Dividing by the units and the periods the total spans
 * puts the two in the same unit; the run states both counts ([`countsOf`]).
 */
export function perUnitPeriod(
  diff: MetricDiff,
  units: number,
  periods: number
): { predicted: number; low: number | null; high: number | null } | null {
  const scale = units * periods;
  if (!Number.isFinite(scale) || scale <= 0) return null;
  if (diff.mean_diff === null || !Number.isFinite(diff.mean_diff)) return null;
  const interval = intervalOf(diff);
  return {
    predicted: diff.mean_diff / scale,
    low: interval ? interval[0] / scale : null,
    high: interval ? interval[1] / scale : null
  };
}

/** What the experiment freezes about the suggestion it tests. */
/** The suggestion a prediction is about: the run, its baseline and its best candidate. */
export interface Suggestion {
  run: DecisionRunView["run"];
  baseline: DecisionCandidate;
  best: DecisionCandidate;
}

export function decisionPrediction(
  { run, baseline, best }: Suggestion,
  diff: MetricDiff,
  { units, periods }: Pick<RunCounts, "units" | "periods">
): DecisionPrediction | null {
  const p = perUnitPeriod(diff, units, periods);
  if (!p || best.ordinal === null || best.ordinal === 0) return null;
  const out: DecisionPrediction = {
    name: run.decision,
    run_id: run.run_id,
    candidate: best.ordinal,
    metric: diff.metric,
    predicted: p.predicted
  };
  if (p.low !== null && p.high !== null) {
    out.predicted_low = p.low;
    out.predicted_high = p.high;
  }
  // A parameter the baseline does not set has no live value to turn back to,
  // so it is left to the lever's own automation rather than frozen half-way.
  const parameters: NonNullable<DecisionPrediction["parameters"]> = {};
  for (const c of changedParameters(baseline.parameters, best.parameters)) {
    if (c.from !== undefined) parameters[c.name] = { from: c.from, to: c.to };
  }
  if (Object.keys(parameters).length > 0) out.parameters = parameters;
  return out;
}

/** A name the experiment can take: the decision and the candidate, lowercase. */
export function experimentNameFor(decision: string, candidate: number): string {
  const base = decision
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "_")
    .replace(/^_+|_+$/g, "");
  return `${base || "decision"}_candidate_${candidate}_live`;
}

/**
 * What the design form starts from: a name, a hypothesis worded by the sign of
 * the prediction ("lowers … by about 5.54", never "raises … by about -5.54"),
 * and the expected direction that sign implies.
 */
export function prefillFor(
  prediction: DecisionPrediction,
  per = "unit-period"
): Pick<DesignFormValues, "experiment" | "hypothesis" | "direction" | "decision"> {
  const lowers = prediction.predicted < 0;
  const verb = lowers ? "lowers" : "raises";
  const size = formatNumber(Math.abs(prediction.predicted));
  return {
    experiment: experimentNameFor(prediction.name, prediction.candidate),
    hypothesis: `Candidate ${prediction.candidate} of decision ${prediction.name} ${verb} ${prediction.metric} by about ${size} per ${per}.`,
    direction: lowers ? "decrease" : "increase",
    decision: prediction
  };
}

/** The experiments that test one of this decision's suggestions, newest design first. */
export function liveTestsOf(items: ExperimentListItem[], decision: string): ExperimentListItem[] {
  return items.filter((e) => e.definition?.outcome?.decision?.name === decision);
}
