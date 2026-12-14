// `@oxy-hq/sdk/decision`, continued: the runs `ctx.math` starts and reads,
// and what their poll route answers. Re-exported from `./index`.

import type { ParameterValue } from "./index";

/** Limits a run asks for. Each only lowers the server's and the spec's own caps. */
export interface DecisionBudgets {
  /** Entities × scenarios × steps × candidates. */
  max_cells?: number;
  wall_seconds?: number;
}

export type DecisionRunStatus = "queued" | "running" | "done" | "partial" | "failed" | "cancelled";

/**
 * One scored candidate of a run. `score`, `metrics` and `vs_baseline` are
 * totals over every entity of the run, so the poll route
 * (`GET …/decisions/runs/{run_id}`) withholds them as `null` from a caller
 * narrowed away from any of the run's entities, or when it cannot confirm
 * which entities the run covers (`DecisionRun.reach` says which). `ctx.math.run`
 * is unscoped and never withholds them: from a function, `score` and `metrics`
 * are always set.
 */
export interface DecisionCandidate {
  /**
   * 0 is the baseline; for `optimize`, the top candidates follow best first.
   * The ranking is an aggregate too: when the poll route withholds the
   * aggregates (`DecisionRun.reach`), every candidate but the baseline has
   * `ordinal` and `role` `null`, and the list is the baseline first, then the
   * rest ordered by their `parameters`, not by score.
   */
  ordinal: number | null;
  /** `null` when the ranking is withheld (see `ordinal`); the baseline keeps its role. */
  role: "baseline" | "evaluated" | "top" | "infeasible" | null;
  parameters: Record<string, ParameterValue>;
  /**
   * `null` when the ranking is withheld (see `ordinal`), except the baseline's:
   * a halving search cuts candidates by rank, so fewer scenarios means ranked lower.
   */
  scenarios_scored: number | null;
  /**
   * The goal over the scenarios the search scored: for `optimize`'s top
   * candidates, the ones they were picked on, so `value` reads high.
   * `null` only when the poll route withheld it (`DecisionRun.reach`).
   */
  score: DecisionCandidateScore | null;
  /**
   * `null` only when the poll route withheld it (`DecisionRun.reach`). A `mean`
   * or quantile is `null` where it was not a finite number.
   */
  metrics: Record<string, DecisionMetricSummary> | null;
  /**
   * Paired differences against the baseline; `null` on the baseline itself,
   * and when the poll route withheld it. A tested entry's `inference` has the
   * raw `p_value` and `p_adjusted`, Holm-adjusted over the top's tests across
   * every top candidate and metric.
   */
  vs_baseline: unknown[] | null;
}

/** One metric's total over the scenarios: its mean and quantiles (`p5`, `p50`, …). */
export interface DecisionMetricSummary {
  /** `null` when it was not a finite number. */
  mean: number | null;
  /** `null` where the quantile was not a finite number. */
  quantiles: Record<string, number | null>;
}

/**
 * A goal score: `value` is higher-is-better (negated when minimizing); `null`
 * when the goal could not be computed (no scenarios, or not finite).
 */
export interface DecisionScore {
  value: number | null;
  feasible: boolean;
  violations: DecisionViolation[];
}

/**
 * A constraint the score breaks. A side that could not be evaluated (no values,
 * or not finite) is `null`, and so is `margin` then: there is no distance to
 * report. An unevaluable constraint counts as violated.
 */
export interface DecisionViolation {
  constraint: string;
  lhs: number | null;
  rhs: number | null;
  /** How far off: > 0, or 0 on a strict tie. */
  margin: number | null;
}

/** A candidate's `score`, with its holdout re-score when it has one. */
export interface DecisionCandidateScore extends DecisionScore {
  /**
   * `optimize`'s baseline and top only: the goal re-scored on the fresh
   * scenarios `vs_baseline` is tested on, which the search never saw.
   * `null` elsewhere and when wall time ran out first; absent on runs stored
   * before it was reported.
   */
  holdout?: DecisionScore | null;
  /**
   * A candidate the search ranked top whose `holdout` breaks a constraint its
   * own score met: feasible only on the scenarios it was picked on, so it is
   * listed with role `infeasible` though `feasible` is `true`. `false`
   * without a `holdout`; absent on runs stored before it was reported.
   */
  holdout_infeasible?: boolean;
}

/** What a run says about one platform input (`DecisionRun.run.input_notes`). */
export interface DecisionInputNote {
  /** The input's `source`: `projection`, `forecast` or `empirical`. */
  source: string;
  /** The join group (its `time_dimension`), when the input draws dates. */
  group?: string;
  /** Sampled on its own: alone in its join group, or noise from a declared spread. */
  independent: boolean;
  /** A `projection` / `empirical` input with no `fit_only_when`. */
  fitted_without_censoring: boolean;
  /** A `forecast` input whose error is the declared `spread`, not learned. */
  declared_spread: boolean;
  /**
   * Drawn values below zero (before any floor), once the run has finished;
   * `null` when the count is unknown (`negative_draws_partial`).
   */
  negative_draws?: number | null;
  /**
   * A resumed attempt loaded batches an earlier attempt drew, so it never saw
   * their draws: `negative_draws` is unknown, not short. Absent when false.
   */
  negative_draws_partial?: true;
  /** The join group's history grid, in steps. */
  history_steps?: number;
  /** Of those, the steps no `fit_only_when` masked: the dates the bootstrap may draw. */
  observable_steps?: number;
  /**
   * A `projection`'s regressors: each one's fitted effect (the lift per unit of
   * the regressor), the mean over the entities. Absent without regressors, and
   * when withheld from a narrowed caller (`DecisionRun.reach`).
   */
  regressors?: Record<string, number>;
}

/**
 * A causal edge a run used. A `fitted` or `measured` edge carries `fit`: the
 * fitted coefficient with its standard error, `t`, the range the run sampled,
 * how many steps and entities it read and whether `fit_only_when` masked them
 * (fitted), or the slope and the experiments that measured it (measured).
 * Also in `optimize`'s sensitivity under `edges_used`.
 */
export interface EdgeUsed {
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
 * `optimize`'s per-entity suggestion (`sensitivity.per_entity`), for a decision
 * with `per_entity` parameters: one row per entity and parameter, its live value
 * beside the suggested one, chosen by coordinate ascent over each entity's own
 * levels. `score`, `metrics`, `predicted`, `additivity_gap` and the holdout
 * `vs_baseline` are over every entity (absent for a caller narrowed away from
 * any). A quantile goal or a constraint over totals makes the result a local
 * optimum, never worse than live by `predicted`.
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
  /** The suggested vector simulated on the search's scenarios. */
  score?: unknown;
  metrics?: Record<string, DecisionMetricSummary>;
  /**
   * The score the ascent ranked by: each entity's contribution summed, which
   * assumes entities add up.
   */
  predicted?: unknown;
  /**
   * `score` minus `predicted` in the goal's value: about zero when entities add
   * up; a gap means the module couples them (a shared budget, say), so the
   * ranking held for the prediction only. `null` when either has no value.
   */
  additivity_gap?: number | null;
  vs_baseline?: unknown[];
  passes: number;
  converged: boolean;
}

/** What `ctx.math.run(runId)` resolves to: the run, its candidates and its sensitivity. */
export interface DecisionRun {
  run: {
    run_id: string;
    decision: string;
    /** The app that started the run; `null` when a person started it. */
    app: string | null;
    /**
     * The apps whose build listed the decision when the run started (`decisions` in
     * their oxy-app.json), and the levers each owns. Absent when no app listed it.
     */
    apps?: { app: string; levers: string[] }[];
    environment: string | null;
    mode: "evaluate" | "optimize" | "backtest";
    status: DecisionRunStatus;
    progress: { batches_done: number; batches_planned: number | null };
    /** What the run was computed from; `null` until its first start pins it. */
    hashes: {
      spec: string | null;
      control_schema_revision: string | null;
      module: string | null;
      initial_state: string | null;
      current_parameters: string | null;
    };
    /** The run's seed as a decimal string; `null` until pinned. */
    seed: string | null;
    /** Why a `partial` run stopped short (its wall time, say). */
    partial_reason: string | null;
    detail_status: string | null;
    error: string | null;
    budgets: DecisionBudgets;
    inputs_as_of: Record<string, string>;
    /**
     * Per platform input (`projection`, `forecast`, `empirical`), by input
     * name: what the run says about it. `null` until the run closes, and for a
     * run with only `custom` inputs.
     */
    input_notes: Record<string, DecisionInputNote> | null;
    /**
     * What the candidates' metric totals sum over: the entities simulated and
     * the horizon. `null` before the run starts, for a backtest, or when the
     * decision's spec no longer loads.
     */
    span: DecisionRunSpan | null;
    queued_at: string;
    started_at: string | null;
    finished_at: string | null;
  };
  candidates: DecisionCandidate[];
  /**
   * `optimize`'s sensitivity by parameter and edge, with `causal_floor_hits`: per
   * multiply causal edge, the row-steps its factor was floored at 0 (an input it
   * would have driven negative). `null` for `evaluate`.
   */
  sensitivity: { per_entity?: DecisionPerEntitySuggestion; [key: string]: unknown } | null;
  /**
   * Why the cross-entity aggregates were withheld, in words; `null` when
   * nothing was. The poll route withholds candidates' `score` / `metrics` /
   * `vs_baseline` and their ranking (order, `ordinal`, `role`,
   * `scenarios_scored`), the row count in `run.detail_status` (it reads
   * `written`), the sensitivity's `parameters` / `edges` /
   * `causal_floor_hits` and a backtest's `total` / `counterfactual` from a
   * caller narrowed away from any of the run's entities, or when the run's
   * entities could not be listed to confirm it is not. The run's status,
   * progress and error always stay. `ctx.math.run` is unscoped, so from a
   * function this is always `null` and nothing is withheld.
   */
  reach: string | null;
  /** A backtest's report; `null` for every other mode, and until it closes. */
  backtest: DecisionBacktest | null;
}

/** `DecisionRun.run.span`: what a run's metric totals sum over. */
export interface DecisionRunSpan {
  /** Entities simulated; `null` when withheld from a narrowed caller (`DecisionRun.reach`). */
  entities: number | null;
  /** The decision's `entities.key`: what one entity is. */
  entity_key: string;
  /** Horizon steps each scenario ran. */
  periods: number;
  step: "hour" | "day" | "week";
}

/** One compared output of a backtest against its actual measure. */
export interface DecisionBacktestRow {
  output: string;
  /** Summed over the window. */
  simulated: number;
  actual: number;
  /** `(simulated − actual) / actual`; `null` when the actual is 0. */
  error_pct: number | null;
}

/**
 * A backtest's report (`DecisionRun.backtest`): the then-live run replayed on
 * the window's actual inputs, against each `backtest.compare` measure. The
 * shape follows the decision spec format, which may still move.
 */
export interface DecisionBacktest {
  window: { start: string; end: string; as_of: string; step: string; steps: number };
  /**
   * Per entity per compared output. The poll route keeps only the entities in
   * the caller's reach; `ctx.math.run` is unscoped.
   */
  per_entity: (DecisionBacktestRow & { entity: string })[];
  /** Over every entity; `null` when withheld from a narrowed caller (`reach`). */
  total: DecisionBacktestRow[] | null;
  /**
   * Per candidate (by ordinal), its totals against the then-live run's on the
   * same actuals; its candidate row's `vs_baseline` is the paired comparison
   * (one pair per metric: one scenario, so no interval). `null` when withheld.
   */
  counterfactual:
    | {
        candidate: number;
        /** `false` when wall time cut the candidate short; its `total` is then `null`. */
        scored: boolean;
        total: { output: string; simulated: number; then_live: number; diff: number }[] | null;
      }[]
    | null;
  /** Every causal edge the replay leaned on, with where its coefficient came from. */
  edges_used: EdgeUsed[];
  /**
   * Entities of today's list the window could not replay, left out of the
   * replay and of `per_entity` / `total`: `new` (no history before the window's
   * start), `under_fit_floor` (too little of it to fit) or `no_actuals`
   * (nothing for it over the window). `detail` says what was missing. The poll
   * route keeps only the entities in the caller's reach, as `per_entity`.
   */
  skipped: {
    entity: string;
    reason: "new" | "under_fit_floor" | "no_actuals";
    detail: string;
  }[];
  notes: {
    /**
     * `forecast` inputs the policies did not see: with no past forecasts
     * (`error_measure`), their only view of the window is its realized actual.
     */
    forecast_view_omitted: string[];
    /**
     * Per `backtest.observed_actions` action, the entity-steps replayed as actually done
     * (a person's override) rather than as the policy decided.
     */
    observed_actions?: Record<string, number>;
    /**
     * Per compared output with `backtest.observable`, the entity-buckets compared: where
     * its actual was a real reading (on sale, in stock).
     */
    observable?: Record<string, number>;
  };
}

/** `ctx.math.simulate`'s options: `evaluate`, or `backtest`. */
export type DecisionSimulateOptions = DecisionEvaluateOptions | DecisionBacktestOptions;

/** Simulate the candidates given, on the decision's sampled scenarios. */
export interface DecisionEvaluateOptions {
  mode: "evaluate";
  /** Each `{ <parameter>: value }`; at least one. */
  candidates: Record<string, ParameterValue>[];
  budgets?: DecisionBudgets;
  /**
   * Keep each entity's per-step values (state, inputs, actions, outputs), for
   * `ctx.math.detail` to read back: what the decision does per entity, not
   * only its totals. Off unless asked.
   */
  detail?: boolean;
}

/**
 * Replay a past window on its actual inputs, as one scenario, and report the
 * outputs against the decision's `backtest.compare` measures. With
 * `candidates`, a counterfactual replay: each is paired against the then-live
 * run.
 */
export interface DecisionBacktestOptions {
  mode: "backtest";
  /**
   * `[start, end)`, ISO dates or date-times (UTC); `start` before `end`, and
   * the window over: a bucket not yet finished has no actuals. At most the
   * decision's `horizon.length` buckets.
   */
  window: { start: string; end: string };
  /** The then-live parameters; omitted, `currentParameters(ctx, { asOf: start })`. */
  parameters?: Record<string, ParameterValue>;
  candidates?: Record<string, ParameterValue>[];
  budgets?: DecisionBudgets;
}

/** `ctx.math.optimize`'s options. */
export interface DecisionOptimizeOptions {
  budgets?: DecisionBudgets;
  /** Keep per-entity per-step detail for the baseline and the top candidates. */
  detail?: boolean;
  /**
   * Parameters the search holds at their live values: with the other side's levers held,
   * a run searches only this side's (the "alone" half of a with/without comparison).
   */
  hold?: string[];
  /**
   * The baseline's live values, over what the decision's `currentParameters` answers:
   * the settings the app runs with when a loader cannot read them (they live in the
   * app's own database). Each must be a value the decision takes, inside its bounds.
   */
  parameters?: Record<string, ParameterValue>;
}

/**
 * One stored row of `ctx.math.liveParameters`: an entity's live value (or hand override)
 * of a lever, with the app that wrote it and when.
 */
export interface DecisionLiveRow {
  entity: string;
  parameter: string;
  value: ParameterValue;
  app: string;
  /** ISO date-time (UTC) of the last write. */
  updatedAt: string | null;
}

/**
 * The decision's stored rows, kept by the platform: the live values a run folds in where
 * `currentParameters` did not answer, and the hand overrides a run holds entities at
 * (never searched, exempt from bounds).
 */
export interface DecisionLiveParameters {
  values: DecisionLiveRow[];
  overrides: DecisionLiveRow[];
}

/** One `{ entity, parameter, value }` row to write. */
export interface DecisionLiveValue {
  entity: string;
  parameter: string;
  value: ParameterValue;
}

/** One `{ entity, parameter }` key to remove. */
export interface DecisionLiveKey {
  entity: string;
  parameter: string;
}

/**
 * `ctx.math.setLiveParameters`' rows, all of levers this app owns (its `oxy-app.json`
 * `decisions.<name>.levers`). Values are checked as a run would check them (a
 * `per_entity` lever, inside its bounds); overrides only to be of the lever's type.
 * Removing is limited to rows this app wrote; a key may not be both written and removed.
 * At most 10 000 rows per call.
 */
export interface DecisionLiveWrite {
  values?: DecisionLiveValue[];
  overrides?: DecisionLiveValue[];
  remove?: { values?: DecisionLiveKey[]; overrides?: DecisionLiveKey[] };
}

/** What a `setLiveParameters` call stored and deleted. */
export interface DecisionLiveWriteResult {
  written: number;
  removed: number;
}

/** `ctx.math.detail`'s filters. Each narrows the rows; none is every row. */
export interface DecisionDetailOptions {
  /** The candidate by its ordinal: 0 is the baseline, then the evaluated candidates in order. */
  candidate?: number;
  entity?: string;
  /** `state.<x>` (after the step), `inputs.<x>`, `actions.<x>` or `outputs.<x>`. */
  field?: string;
  /** At most this many rows, 1 to 10 000 (the default); `truncated` says when more matched. */
  limit?: number;
}

/** One entity's value of one field at one step, summarized over the run's scenarios. */
export interface DecisionDetailRow {
  candidate: number;
  entity: string;
  t: number;
  field: string;
  /** By quantile (`p50`, …); `null` where the value was not a finite number. With one scenario every quantile is the value. */
  quantiles: Record<string, number | null>;
}

/** What `ctx.math.detail` resolves to: the detail route's view, unscoped as `ctx.math.run` is. */
export interface DecisionDetail {
  rows: DecisionDetailRow[];
  /** More rows matched than `limit`. */
  truncated: boolean;
  /** Whether the run kept its detail (`written`), or why not; `null` for a run that was not asked to. */
  detail_status: string | null;
  /** Always `null` from a function. */
  reach: string | null;
}
