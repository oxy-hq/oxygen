/**
 * The decision engine's run routes (`/api/projects/{id}/decisions/runs*`), as
 * the IDE's Decisions page reads them. The poll shape mirrors the SDK's
 * `@oxy-hq/sdk/decision` `DecisionRun` (the fleet image builds the web-app without the
 * SDK's sources, so it cannot import it), and `decision.contract.test.ts` holds it to the
 * same runs the server serializes: `sdk/typescript/src/decision/contract/run.*.json`.
 */

export const DECISION_RUN_STATUSES = [
  "queued",
  "running",
  "done",
  "partial",
  "failed",
  "cancelled"
] as const;

export type DecisionRunStatus = (typeof DECISION_RUN_STATUSES)[number];

export type DecisionMode = "evaluate" | "optimize" | "backtest";

export type ParameterValue = number | string | boolean;

export interface DecisionProgress {
  batches_done: number;
  batches_planned: number | null;
}

/** One paired comparison of a candidate against the baseline, per metric. */
export interface MetricDiff {
  metric: string;
  n_pairs?: number;
  mean_diff: number | null;
  inference?:
    | {
        std_error: number;
        t: number;
        dof: number;
        p_value: number;
        /** Holm-adjusted over the run's top × metrics tests; null outside a family. */
        p_adjusted?: number | null;
        confidence: number;
        interval: [number, number];
      }
    | { withheld: string };
}

/**
 * A constraint the score breaks. A side that could not be evaluated (no values, or not
 * finite) is `null`, and so is `margin` then: there is no distance to report. An
 * unevaluable constraint counts as broken.
 */
export interface ConstraintViolation {
  constraint: string;
  lhs: number | null;
  rhs: number | null;
  /** How far off: > 0, or 0 on a strict tie; `null` when a side is. */
  margin: number | null;
}

export interface DecisionScore {
  value: number | null;
  feasible: boolean;
  violations: ConstraintViolation[];
  /**
   * An `optimize` candidate's goal re-scored on the unseen holdout scenarios; `null`
   * without one. Absent on runs stored before it was recorded.
   */
  holdout?: DecisionScore | null;
  /**
   * The candidate breaks a constraint on the holdout that `violations` shows it met: a top
   * candidate demoted to `infeasible` while `feasible` stays `true`. Absent on older runs.
   */
  holdout_infeasible?: boolean;
}

/** An `optimize`'s best candidate against the baseline, on the runs list. */
export interface DecisionSuggestion {
  baseline: Record<string, ParameterValue>;
  parameters: Record<string, ParameterValue>;
  vs_baseline: MetricDiff[] | null;
  score: DecisionScore | null;
}

export interface DecisionRunListItem {
  run_id: string;
  decision: string;
  app: string | null;
  environment: string | null;
  mode: DecisionMode;
  status: DecisionRunStatus;
  progress: DecisionProgress;
  partial_reason: string | null;
  error: string | null;
  detail_status: string | null;
  candidates: number;
  suggestion: DecisionSuggestion | null;
  /** Why `suggestion` was withheld; `null` when it was not. */
  reach: string | null;
  queued_at: string;
  started_at: string | null;
  finished_at: string | null;
}

export interface DecisionRunList {
  runs: DecisionRunListItem[];
  total: number;
  counts: Partial<Record<DecisionRunStatus, number>>;
  in_flight: { count: number; max: number };
  /** `null` when the workspace has no promoted revision. */
  decisions: { name: string; apps: string[] }[] | null;
}

export interface DecisionRunsFilter {
  status?: DecisionRunStatus;
  decision?: string;
  limit?: number;
  offset?: number;
}

export interface DecisionCandidate {
  ordinal: number | null;
  role: "baseline" | "evaluated" | "top" | "infeasible" | null;
  parameters: Record<string, ParameterValue>;
  scenarios_scored: number | null;
  score: DecisionScore | null;
  /** A `mean` or quantile is `null` where it was not a finite number. */
  metrics: Record<string, DecisionMetricSummary> | null;
  vs_baseline: MetricDiff[] | null;
}

/** One metric's total over the scenarios: its mean and quantiles (`p5`, `p50`, …). */
export interface DecisionMetricSummary {
  mean: number | null;
  quantiles: Record<string, number | null>;
}

export interface DecisionInputNote {
  source: string;
  group?: string;
  independent: boolean;
  fitted_without_censoring: boolean;
  declared_spread: boolean;
  negative_draws?: number | null;
  negative_draws_partial?: true;
  history_steps?: number;
  observable_steps?: number;
  /**
   * A `projection`'s regressors: each one's fitted effect (the lift per unit of the
   * regressor), the mean over the entities. Absent without regressors, and when withheld
   * from a narrowed caller (`reach`).
   */
  regressors?: Record<string, number>;
}

/** A causal edge a run used: a `fitted` or `measured` edge carries its `fit`. */
export interface DecisionEdgeUsed {
  edge: string;
  source: "assumed" | "fitted" | "measured";
  fit?:
    | {
        coefficient: number;
        std_error: number;
        t: number;
        range: { low: number; likely: number; high: number };
        observations: number;
        entities: number;
        lookback_steps: number;
        fitted_without_censoring: boolean;
      }
    | {
        coefficient: number;
        experiments: string[];
        /** The measured lift per unit of the driver, when the edge reads one. */
        lift_per_unit?: number;
      };
}

/**
 * `optimize`'s per-entity suggestion, for a decision with `per_entity` parameters: each
 * entity's live value beside the suggested one. `score`, `metrics`, `predicted`,
 * `additivity_gap` and `vs_baseline` are over every entity, absent for a caller narrowed
 * away from any.
 */
export interface DecisionPerEntitySuggestion {
  method: "coordinate_ascent";
  rows: {
    entity: string;
    parameter: string;
    /** `null` when the value could not be decoded as one the lever takes. */
    live: ParameterValue | null;
    suggested: ParameterValue | null;
  }[];
  /** The suggested values simulated together on the search's scenarios. */
  score?: DecisionScore;
  metrics?: Record<string, DecisionMetricSummary>;
  /** The score the search ranked by: each entity's contribution summed. */
  predicted?: DecisionScore;
  /**
   * `score` minus `predicted` in the goal's value: about zero when entities add up.
   * `null` when either has no value. Absent on runs stored before it was recorded.
   */
  additivity_gap?: number | null;
  vs_baseline?: MetricDiff[];
  passes: number;
  converged: boolean;
}

export interface ParameterSensitivity {
  parameter: string;
  points: [number, number][];
  spread: number | null;
}

export interface DecisionSensitivity {
  parameters?: ParameterSensitivity[];
  edges?: {
    edge: string;
    best: { at_low: number | null; at_high: number | null };
    baseline: { at_low: number | null; at_high: number | null };
  }[];
  edges_used?: DecisionEdgeUsed[];
  overridden?: { entity: string; parameter: string; value: ParameterValue }[];
  causal_floor_hits?: Record<string, number>;
  per_entity?: DecisionPerEntitySuggestion;
}

export interface DecisionRunSpan {
  entities: number | null;
  /** The decision's `entities.key`: what one entity is. */
  entity_key: string;
  periods: number;
  step: "hour" | "day" | "week";
}

/** `GET …/decisions/runs/{run_id}`. */
export interface DecisionRunView {
  run: {
    run_id: string;
    decision: string;
    app: string | null;
    /**
     * The apps whose build listed the decision when the run started, and the levers each
     * owns. Absent when no app listed it.
     */
    apps?: { app: string; levers: string[] }[];
    environment: string | null;
    mode: DecisionMode;
    status: DecisionRunStatus;
    progress: DecisionProgress;
    hashes: {
      spec: string | null;
      control_schema_revision: string | null;
      module: string | null;
      initial_state: string | null;
      current_parameters: string | null;
    };
    seed: string | null;
    partial_reason: string | null;
    detail_status: string | null;
    error: string | null;
    budgets: { max_cells?: number; wall_seconds?: number };
    inputs_as_of: Record<string, string>;
    input_notes: Record<string, DecisionInputNote> | null;
    /**
     * What the candidates' metric totals sum over: the entities the run simulated and its
     * horizon. `null` before the run starts, for a backtest, or on a run read before the
     * field existed; `entities` is `null` when withheld from a caller narrowed by reach.
     */
    span?: DecisionRunSpan | null;
    queued_at: string;
    started_at: string | null;
    finished_at: string | null;
  };
  candidates: DecisionCandidate[];
  sensitivity: DecisionSensitivity | null;
  backtest: unknown | null;
  reach: string | null;
}

/** `GET …/decisions/runs/{run_id}/detail`. */
export interface DecisionDetailView {
  rows: {
    candidate: number;
    entity: string;
    t: number;
    field: string;
    quantiles: Record<string, number | null>;
  }[];
  truncated: boolean;
  detail_status: string | null;
  reach: string | null;
}

/** One candidate in a search round, best first. */
export interface DecisionSearchEntry {
  /** The search's own id; 0 is the live parameters. */
  candidate: number;
  /** The stored candidate (its page), or `null` for one the search cut. */
  ordinal: number | null;
  role: DecisionCandidate["role"];
  parameters: Record<string, ParameterValue>;
  score: DecisionScore;
  scenarios_scored: number;
  /** Went on to the next round, or, in the last round, made the top. */
  kept: boolean;
}

export interface DecisionSearchRound {
  /** Ranked on scenarios `0..scenarios`. */
  scenarios: number;
  complete: boolean;
  entries: DecisionSearchEntry[];
}

/** `GET …/decisions/runs/{run_id}/search`; `trace` is `null` when withheld (`reach`). */
export interface DecisionSearchView {
  trace: {
    method: "grid" | "halving";
    scenarios: number;
    top_k: number;
    finished: boolean;
    rounds: DecisionSearchRound[];
  } | null;
  reach: string | null;
}
