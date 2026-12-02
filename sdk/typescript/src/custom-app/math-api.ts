// `ctx.math`'s surface, out of `function-context.ts`: a function's decision runs.

import type {
  DecisionDetail,
  DecisionDetailOptions,
  DecisionLiveParameters,
  DecisionLiveWrite,
  DecisionLiveWriteResult,
  DecisionOptimizeOptions,
  DecisionRun,
  DecisionSimulateOptions
} from "../decision";

/**
 * `ctx.math` — start a decision run of this app and read it back. A run is
 * queued on the worker fleet and outlives the function, so a start resolves to
 * its id at once; poll `run(runId)` (or read it on a later invocation) for its
 * status and results.
 *
 * Gated by the fail-closed `decisions` capability (`"decisions": { "enabled":
 * true }`), or every call throws with `DecisionsCapabilityMissing` in its
 * message — in staging and sandboxes too. A run is started **as this app**: it
 * may name only decisions whose `app:` is this app, and read only this app's
 * runs; anything else is `DecisionNotFound`. A run started outside production
 * runs the staging build. Other refusals: `DecisionBadRequest` (an option or a
 * candidate the decision does not take), `DecisionTooManyRuns` (the
 * workspace's in-flight cap), `DecisionRetryable` (the workspace has not
 * compiled yet), `DecisionUnavailable` (the platform failed).
 */
export interface OxyMathApi {
  /**
   * `evaluate`: the given candidates against the baseline. `backtest`: replay
   * a past `window` on its actual inputs (with `candidates`, a counterfactual
   * replay against the then-live run); a window missing, unreadable, backwards
   * or not yet over is `DecisionBadRequest`.
   */
  simulate(name: string, opts: DecisionSimulateOptions): Promise<{ runId: string }>;
  /** Search the decision's parameters for better ones than production's. */
  optimize(name: string, opts?: DecisionOptimizeOptions): Promise<{ runId: string }>;
  /** The run's status, progress, candidates and sensitivity (a backtest's report). */
  run(runId: string): Promise<DecisionRun>;
  /**
   * The newest finished (`done`) run of `name` in `mode` that this app may read, from the
   * function's own environment (production's runs in production), as `run` reads it; `null`
   * when there is none. A nightly job reads its suggestion here (an `optimize` run's
   * `sensitivity.per_entity`, its candidates' `vs_baseline`) and whether the latest
   * backtest passed, and keeps the run id beside what it writes.
   */
  latestRun(
    name: string,
    opts: { mode: "optimize" | "backtest" | "evaluate" }
  ): Promise<DecisionRun | null>;
  /**
   * The per-entity per-step values a run kept (`simulate` with `detail: true`,
   * or `optimize` with it): what the decision did for each entity, such as its
   * action, filtered by candidate, entity and field. A run that is not this
   * app's is `DecisionNotFound`.
   */
  detail(runId: string, opts?: DecisionDetailOptions): Promise<DecisionDetail>;
  /**
   * The decision's stored live values and hand overrides, every app's, in every
   * environment (they are production's: there is no copy per environment).
   */
  liveParameters(name: string): Promise<DecisionLiveParameters>;
  /**
   * Store and remove this app's live values and hand overrides of the levers it owns; the
   * next run reads them. Production only (`DecisionBadRequest` elsewhere): a staging
   * function's write would change what production's runs read.
   */
  setLiveParameters(name: string, write: DecisionLiveWrite): Promise<DecisionLiveWriteResult>;
}
