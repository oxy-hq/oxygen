// `@oxy-hq/sdk/decision` — what a decision module (`functions/<name>.decision.ts`)
// is written against, and what `ctx.math` answers.
//
// Types only, plus `DecisionRowError`. The module runs in the decision isolate
// (`crates/api-custom-apps/src/custom_apps_functions/decision/bootstrap.js`),
// which calls its named exports:
//
//   - `initialState(ctx, entities, opts?)`, `currentParameters(ctx, opts?)`
//     and `sampler(ctx, request)` with a READ-ONLY ctx (queries; every write
//     refuses), once per run. A backtest passes `opts` = `{ asOf }`, the
//     window's start: read the state and parameters as they were then;
//   - `policy(batch)` and `businessLogic(batch)` with a columnar batch and
//     nothing else — no ctx, no clock — once per step per batch of rows. Draw
//     random numbers with `batch.random(row)`; bare `Math.random` throws there
//     (it is seeded, and usable, in the loaders).
//
// A batch is columns: each a `Float64Array` view, one value per row (a history
// or forecast column holds several per row, laid out row by row). A batched
// export answers columns the same way, as `Float64Array`s or arrays of numbers;
// a column of the wrong length, a value that is not a number or a `NaN` fails
// the run naming the export and the step. Throw a `DecisionRowError` to name
// the row (and so the entity) a failure is about.
//
// The shapes follow what the engine sends a module and reads back from it, which
// the decision spec format may still move.

import type { OxyFunctionContext, OxySemanticApi } from "../custom-app/function-context";

/**
 * Throw from a batched export to say which row of the batch failed: the run's
 * error then names that row's entity. The isolate reads `name` and an integer
 * `row` inside the batch; a row outside it names no row.
 *
 * ```ts
 * if (stock[i] < 0) throw new DecisionRowError("stock went negative", i);
 * ```
 */
export class DecisionRowError extends Error {
  override name = "DecisionRowError";
  /** The batch row, `0 ≤ row < batch.shape.rows`. */
  row: number;

  constructor(message: string, row: number) {
    super(message);
    this.row = row;
  }
}

// ── Columns ──────────────────────────────────────────────────────────────────

/** Named columns of a batch, each a view over the batch's one buffer. */
export type Columns = Record<string, Float64Array>;

/** What a batched export may answer for a column: one number per row. */
export type ColumnOut = Float64Array | readonly number[];

/** Named columns an export answers. */
export type ColumnsOut = Record<string, ColumnOut>;

/**
 * A row's own random stream: the next uniform draw in `[0, 1)` for `row`.
 *
 * Each row's stream restarts every call from (run seed, export, `t`, the row's
 * entity, its scenario), never from its candidate or its place in the batch.
 * So every candidate draws the same numbers for the same entity and scenario
 * (a comparison between candidates is paired), and a run draws the same
 * however it is split into batches. `Math.random` is not available in a
 * batched export: one call computes every row, so a shared stream could not
 * be.
 *
 * ```ts
 * for (let r = 0; r < shape.rows; r++) {
 *   const absent = batch.random(r) < 0.05 ? 1 : 0;
 * }
 * ```
 *
 * A `row` that is not an integer in `[0, shape.rows)` throws. A
 * `batch.random` draws only in the call it was handed to: one a module keeps
 * (in a module-level variable, say) and calls in a later call throws.
 */
export type RowRandom = (row: number) => number;

/** How a batch's rows are laid out: candidates × scenarios × entities. */
export interface BatchShape {
  rows: number;
  candidates: number;
  scenarios: number;
  entities: number;
}

/** A policy's batch shape, with its history window and forecast horizon. */
export interface PolicyShape extends BatchShape {
  /** Values per row in each `history` column, oldest first. */
  historyLength: number;
  /** Values per entity in each `forecast` column. */
  forecastSteps: number;
}

/** What a policy sees at step `t`. */
export interface PolicyBatch {
  t: number;
  shape: PolicyShape;
  state: Columns;
  /** `rows × historyLength` per series, oldest first: real history, then simulated steps. */
  history: Columns;
  /** `known.history`: how many of each row's history values are real (not simulated). */
  known: Columns;
  /** `entities × forecastSteps` per series, frozen at the run's start. */
  forecast: Columns;
  attributes: Columns;
  parameters: Columns;
  /** The actions set so far this step, by the policies declared before this one. */
  action: Columns;
  random: RowRandom;
}

/** What coded business logic sees at step `t`. */
export interface BusinessLogicBatch {
  t: number;
  shape: BatchShape;
  state: Columns;
  action: Columns;
  inputs: Columns;
  attributes: Columns;
  parameters: Columns;
  causal: Columns;
  /** What each delay line delivers this step. */
  arrivals: Columns;
  random: RowRandom;
}

type MaybePromise<T> = T | Promise<T>;

/** A policy export: this step's actions, one value per row. Pure. */
export type Policy = (batch: PolicyBatch) => MaybePromise<{ action: ColumnsOut }>;

/**
 * The coded `businessLogic` export: the next state (every `int` / `number`
 * state field), this step's outputs (every declared output), and per delay line
 * the quantity and lag to put in flight — `schedule.<line>` beside
 * `scheduleLag.<line>`, always both. Pure.
 */
export type BusinessLogic = (batch: BusinessLogicBatch) => MaybePromise<{
  state: ColumnsOut;
  outputs: ColumnsOut;
  schedule?: ColumnsOut;
  scheduleLag?: ColumnsOut;
}>;

// ── Loaders ──────────────────────────────────────────────────────────────────

/**
 * The read-only ctx a loader gets: it runs as the app (`appRole: admin`), as a
 * scheduled function does, whoever started the run. It reads the warehouse and
 * the semantic model only: a decision belongs to no app, so no app store
 * (`ctx.oltp`, `ctx.airhouse`, storage, secrets) is open to it, and every write
 * a function's ctx has refuses with "decision models read only". Settings an
 * app keeps in its own database reach a run as `ctx.math.optimize`'s
 * `parameters`, or as live values the app stores (`ctx.math.setLiveParameters`).
 */
export interface DecisionReadContext {
  query: OxyFunctionContext["query"];
  semantic: Pick<OxySemanticApi, "query">;
  log(...args: unknown[]): void;
}

/** One value per entity, in the order the entities were given; a boolean is 0 / 1. */
export type PerEntity = readonly (number | boolean)[];

/** Past values per series: one array per entity, most recent last. */
export type History = Record<string, readonly (readonly number[])[]>;

/** A forecast frozen at the run's start: `steps` values per entity per series. */
export interface Forecast {
  steps: number;
  series: Record<string, readonly (readonly number[])[]>;
}

/** What `initialState` answers for `entities`. */
export interface InitialStateResult {
  /** Every `int` / `number` state field, one value per entity. Delay lines start empty. */
  state: Record<string, PerEntity>;
  attributes?: Record<string, PerEntity>;
  history?: History;
  forecast?: Forecast;
}

/**
 * What a backtest asks its loaders for: the state and parameters as of the
 * window's start. A run of today passes nothing.
 */
export interface LoaderOptions {
  /** The window's first bucket, ISO 8601 in UTC (`2026-09-01T00:00:00Z`). */
  asOf: string;
}

/**
 * `initialState(ctx, entities, opts?)`: today's state, read once per run; with
 * `opts.asOf` (a backtest), the state as of then. A module that ignores
 * `opts` replays from today's state.
 */
export type InitialState = (
  ctx: DecisionReadContext,
  entities: string[],
  opts?: LoaderOptions
) => MaybePromise<InitialStateResult>;

/** A parameter's value: a number, a whole number, a boolean, or one of an enum's values. */
export type ParameterValue = number | boolean | string;

/** What `currentParameters` answers: the live values and the hand overrides in force. */
export interface CurrentParametersResult {
  /** Omitted: the spec's defaults. */
  values?: Record<string, ParameterValue>;
  overrides?: readonly { entity: string; parameter: string; value: ParameterValue }[];
}

/**
 * `currentParameters(ctx, opts?)`: the parameters production runs with today,
 * the baseline; with `opts.asOf` (a backtest), the ones live then.
 */
export type CurrentParameters = (
  ctx: DecisionReadContext,
  opts?: LoaderOptions
) => MaybePromise<CurrentParametersResult | null | undefined>;

/** What a `source: custom` input asks its `sampler` for. */
export interface SamplerRequest {
  input: string;
  entities: string[];
  scenarios: number;
  steps: number;
  seed: number;
}

/**
 * `sampler(ctx, request)`: `scenarios × entities × steps` values laid out
 * `[scenario][entity][t]`, drawn deterministically from `seed`.
 */
export type Sampler = (
  ctx: DecisionReadContext,
  request: SamplerRequest
) => MaybePromise<Float64Array | readonly number[]>;

// ── Runs: what `ctx.math` starts and reads (`./runs`) ─────────────────────

export type * from "./runs";
