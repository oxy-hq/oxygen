import { type Grain, grainOf } from "@/pages/ide/Experiments/grain";
import type {
  DecisionParameterValue,
  DecisionPrediction,
  ExperimentDefinition
} from "@/types/experiment";

/**
 * The design form's state. Every input is the raw text the person typed (or a
 * fixed choice); `toConfig` turns it into the config the server takes. Field
 * names here are the form's own — the config's keys are never shown.
 */
type DesignKind = "waves" | "switchback";
type LeverState = "on" | "off";
type GuardrailKind = "anomaly" | "trigger";

export interface WaveRow {
  switchOn: string;
  /** When a past change ended (observed only): the first day it was off. Empty = not declared. */
  switchOff: string;
  /** Unit (or group) names, separated by commas or new lines. */
  units: string;
}
export interface StratumRow {
  units: string;
}
export interface PeriodRow {
  from: string;
  state: LeverState;
}
/** One filter on a measure: a dimension of its view, and the values kept (or dropped). */
export interface FilterRow {
  dimension: string;
  op: "equals" | "not_equals";
  values: string[];
}
/** The side of an anomaly guardrail's band that trips it; "" = the server's default (the side that hurts). */
type GuardDirection = "" | "increase" | "decrease" | "both";
export interface GuardrailRow {
  kind: GuardrailKind;
  measure: string;
  significance: string;
  direction: GuardDirection;
  when: string;
}

export interface DesignFormValues {
  experiment: string;
  hypothesis: string;
  owner: string;
  forEach: string;
  assignBy: string;
  /** `observed`: a rollout that already happened, declared and analysed from past data; no lever. */
  assignment: "randomised" | "observed";
  /** What the changed units are compared against (observed only): the rest, or a synthetic control built from them. */
  comparison: "untreated" | "synthetic_control" | "prior_year";
  oneDateTest: "welch" | "permutation";
  /** Units kept out of a synthetic control (ones the change may also have reached), as a comma list. */
  exclude: string;
  // lever
  onVia: string;
  offVia: string;
  whenOn: string;
  whenOff: string;
  graceDays: string;
  onClose: "off" | "keep";
  per: "unit" | "wave";
  // schedule
  kind: DesignKind;
  timezone: string;
  timeDimension: string;
  grain: Grain;
  preDays: string;
  postDays: string;
  anticipationDays: string;
  washoutDays: string;
  /** Days read after the lever turns off at close; empty = none. */
  carryoverDays: string;
  periodDays: string;
  /** Percentages, 0–100: the floors read as "at least 90%". */
  coverageFloor: string;
  complianceFloor: string;
  // set by pricing
  waves: WaveRow[];
  strata: StratumRow[];
  periods: PeriodRow[];
  seed: string;
  mdeAtProposal: string;
  priorValue: string;
  priorSource: "declared" | "fitted";
  /**
   * The decision run whose suggestion this tests, carried as written: the form
   * shows it and can drop it, never edit its numbers (they came from the run).
   */
  decision: DecisionPrediction | null;
  // outcome
  target: string;
  targetFilter: FilterRow[];
  /** Empty = a plain outcome; a measure = the outcome is target ÷ this, per unit. */
  denominator: string;
  /** How the change is read: in the measure's units, or as a % lift per unit (past data only). */
  scale: "units" | "proportional";
  driver: string;
  driverFilter: FilterRow[];
  direction: "increase" | "decrease";
  family: string;
  alpha: string;
  /** A percentage, 0–100. */
  power: string;
  sibling: string;
  siblingFilter: FilterRow[];
  guardrails: GuardrailRow[];
}

/** The server's defaults (crates/experiment/core/src/config.rs): a field left at one is not sent. */
export const DEFAULTS = {
  coverageFloor: 0.9,
  complianceFloor: 0.8,
  family: 1,
  alpha: 0.05,
  power: 0.8
} as const;

export const newWave = (): WaveRow => ({ switchOn: "", switchOff: "", units: "" });
export const newStratum = (): StratumRow => ({ units: "" });
export const newPeriod = (): PeriodRow => ({ from: "", state: "on" });
export const newFilter = (): FilterRow => ({ dimension: "", op: "equals", values: [] });
export const newGuardrail = (): GuardrailRow => ({
  kind: "anomaly",
  measure: "",
  // 3σ: at 2σ a day is flagged by chance one time in twenty.
  significance: "0.9973",
  direction: "",
  when: ""
});

/** A share (0.9) as the percentage text the form shows ("90"), without float noise. */
const toPercentText = (share: number) => String(Number((share * 100).toPrecision(12)));

export function emptyDesignValues(): DesignFormValues {
  return {
    experiment: "",
    hypothesis: "",
    owner: "",
    forEach: "",
    assignBy: "",
    assignment: "randomised",
    comparison: "untreated",
    oneDateTest: "welch",
    exclude: "",
    onVia: "",
    offVia: "",
    whenOn: "",
    whenOff: "",
    graceDays: "",
    onClose: "off",
    per: "unit",
    kind: "waves",
    timezone: "UTC",
    timeDimension: "",
    grain: "day",
    preDays: "",
    postDays: "",
    anticipationDays: "0",
    washoutDays: "0",
    carryoverDays: "",
    periodDays: "7",
    coverageFloor: toPercentText(DEFAULTS.coverageFloor),
    complianceFloor: toPercentText(DEFAULTS.complianceFloor),
    waves: [],
    strata: [],
    periods: [],
    seed: "",
    mdeAtProposal: "",
    priorValue: "",
    priorSource: "declared",
    decision: null,
    target: "",
    denominator: "",
    scale: "units",
    targetFilter: [],
    driver: "",
    driverFilter: [],
    direction: "increase",
    family: String(DEFAULTS.family),
    alpha: String(DEFAULTS.alpha),
    power: toPercentText(DEFAULTS.power),
    sibling: "",
    siblingFilter: [],
    guardrails: []
  };
}

// ---- config -> form ---------------------------------------------------------

type Loose = Record<string, unknown>;
const obj = (v: unknown): Loose =>
  v !== null && typeof v === "object" && !Array.isArray(v) ? (v as Loose) : {};
const list = (v: unknown): unknown[] => (Array.isArray(v) ? v : []);
const text = (v: unknown, fallback = ""): string =>
  typeof v === "string" ? v : typeof v === "number" ? String(v) : fallback;
const percent = (v: unknown, fallback: string): string =>
  typeof v === "number" ? toPercentText(v) : fallback;
const names = (v: unknown): string =>
  list(v)
    .map((u) => text(u))
    .join(", ");
const oneOf = <T extends string>(v: unknown, options: readonly T[], fallback: T): T =>
  options.includes(v as T) ? (v as T) : fallback;

function filterRows(v: unknown): FilterRow[] {
  return list(v).map((f) => ({
    dimension: text(obj(f).dimension),
    op: oneOf(obj(f).op, ["equals", "not_equals"] as const, "equals"),
    values: list(obj(f).values).map((x) => text(x))
  }));
}

function guardrailRow(g: unknown): GuardrailRow {
  const c = obj(obj(g).criteria);
  return {
    kind: oneOf(c.type, ["anomaly", "trigger"] as const, "anomaly"),
    measure: text(c.measure),
    significance: text(c.significance),
    direction: oneOf(c.direction, ["increase", "decrease", "both"] as const, ""),
    when: text(c.when)
  };
}

/** A stored `outcome.decision`, when it has the shape the server wrote. */
function decisionOf(v: unknown): DecisionPrediction | null {
  const d = obj(v);
  const isNum = (x: unknown): x is number => typeof x === "number" && Number.isFinite(x);
  if (typeof d.name !== "string" || typeof d.run_id !== "string") return null;
  if (typeof d.metric !== "string" || !isNum(d.candidate) || !isNum(d.predicted)) return null;
  const out: DecisionPrediction = {
    name: d.name,
    run_id: d.run_id,
    candidate: d.candidate,
    metric: d.metric,
    predicted: d.predicted
  };
  if (isNum(d.predicted_low) && isNum(d.predicted_high)) {
    out.predicted_low = d.predicted_low;
    out.predicted_high = d.predicted_high;
  }
  const parameters = parametersOf(d.parameters);
  if (parameters) out.parameters = parameters;
  return out;
}

const isParam = (x: unknown): x is DecisionParameterValue =>
  (typeof x === "number" && Number.isFinite(x)) || typeof x === "string" || typeof x === "boolean";

/** The frozen parameter moves, keeping only the well-formed ones; none → undefined. */
function parametersOf(v: unknown): DecisionPrediction["parameters"] {
  const out: NonNullable<DecisionPrediction["parameters"]> = {};
  for (const [name, change] of Object.entries(obj(v))) {
    const c = obj(change);
    if (isParam(c.from) && isParam(c.to)) out[name] = { from: c.from, to: c.to };
  }
  return Object.keys(out).length > 0 ? out : undefined;
}

/** The `outcome` block's fields of the form. */
function outcomeValues(outcome: Loose, base: DesignFormValues) {
  const prior = outcome.prior_coefficient ? obj(outcome.prior_coefficient) : null;
  return {
    mdeAtProposal: text(outcome.mde_at_proposal),
    priorValue: prior ? text(prior.value) : "",
    priorSource: oneOf(prior?.source, ["declared", "fitted"] as const, base.priorSource),
    decision: decisionOf(outcome.decision),
    target: text(outcome.target),
    denominator: text(outcome.denominator),
    scale: oneOf(outcome.scale, ["units", "proportional"] as const, base.scale),
    targetFilter: filterRows(outcome.target_filter),
    driver: text(outcome.driver),
    driverFilter: filterRows(outcome.driver_filter),
    direction: oneOf(outcome.direction, ["increase", "decrease"] as const, base.direction),
    family: text(outcome.family, base.family),
    alpha: text(outcome.alpha, base.alpha),
    power: percent(outcome.power, base.power)
  };
}

/**
 * A design (a stored version, or a parsed import that may leave keys out) as
 * form values. Anything absent takes the form's default, which is the server's.
 */
export function toFormValues(input: Partial<ExperimentDefinition> | Loose): DesignFormValues {
  const base = emptyDesignValues();
  const c = obj(input);
  const lever = obj(c.lever);
  const readBack = obj(lever.read_back);
  const design = obj(c.design);
  const switchback = design.switchback ? obj(design.switchback) : null;
  const outcome = obj(c.outcome);
  return {
    ...base,
    experiment: text(c.experiment),
    hypothesis: text(c.hypothesis),
    owner: text(c.owner),
    forEach: text(c.for_each),
    assignBy: text(c.assign_by),
    assignment: design.assignment === "observed" ? "observed" : "randomised",
    comparison: oneOf(
      design.comparison,
      ["untreated", "synthetic_control", "prior_year"] as const,
      base.comparison
    ),
    oneDateTest: oneOf(design.one_date_test, ["welch", "permutation"] as const, base.oneDateTest),
    exclude: names(design.exclude),
    onVia: text(obj(lever.on).via),
    offVia: text(obj(lever.off).via),
    whenOn: text(readBack.when_on),
    whenOff: text(readBack.when_off),
    graceDays: text(readBack.grace_days),
    onClose: oneOf(lever.on_close, ["off", "keep"] as const, base.onClose),
    per: oneOf(lever.per, ["unit", "wave"] as const, base.per),
    kind: switchback ? "switchback" : "waves",
    timezone: text(design.timezone, base.timezone),
    timeDimension: text(design.time_dimension),
    grain: grainOf(design.grain),
    preDays: text(design.pre_days),
    postDays: text(design.post_days),
    anticipationDays: text(design.anticipation_days, base.anticipationDays),
    washoutDays: text(design.washout_days, base.washoutDays),
    carryoverDays: text(design.carryover_days),
    periodDays: switchback ? text(switchback.period_days) : base.periodDays,
    coverageFloor: percent(design.coverage_floor, base.coverageFloor),
    complianceFloor: percent(design.compliance_floor, base.complianceFloor),
    waves: list(design.waves).map((w) => ({
      switchOn: text(obj(w).switch_on),
      switchOff: text(obj(w).switch_off),
      units: names(obj(w).units)
    })),
    strata: list(design.strata).map((s) => ({ units: names(s) })),
    periods: list(switchback?.periods).map((p) => ({
      from: text(obj(p).from),
      state: oneOf(obj(p).state, ["on", "off"] as const, "on")
    })),
    seed: text(design.seed),
    ...outcomeValues(outcome, base),
    sibling: text(obj(c.substitution_check).sibling),
    siblingFilter: filterRows(obj(c.substitution_check).filter),
    guardrails: list(c.guardrails).map(guardrailRow)
  };
}
