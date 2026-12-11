// A decision module written against `@oxy-hq/sdk/decision`, the way an app's
// `functions/<name>.decision.ts` is. `index.test.ts` type-checks this file on
// its own: every export must satisfy its type, and every `@ts-expect-error`
// below must still be an error, so a type that loosens fails as surely as one
// that breaks.

import type { OxyMathApi } from "../custom-app/function-context";
import {
  type BusinessLogic,
  type BusinessLogicBatch,
  type Columns,
  type CurrentParameters,
  type DecisionBudgets,
  type DecisionCandidate,
  DecisionRowError,
  type DecisionRun,
  type DecisionSimulateOptions,
  type Forecast,
  type History,
  type InitialState,
  type Policy,
  type PolicyBatch,
  type Sampler
} from "./index";

export const initialState: InitialState = async (ctx, entities) => {
  const { rows } = await ctx.query("SELECT sku, on_hand FROM stock");
  const onHand = entities.map((sku) => Number(rows.find((r) => r.sku === sku)?.on_hand ?? 0));
  const history: History = { sales: entities.map(() => [3, 4, 5]) };
  const forecast: Forecast = { steps: 2, series: { demand: entities.map(() => [4, 4]) } };
  return {
    state: { stock: onHand },
    attributes: { fba: entities.map(() => true) },
    history,
    forecast
  };
};

export const currentParameters: CurrentParameters = async (ctx, opts) => {
  // A backtest asks as of its window's start.
  const rows = opts
    ? await ctx.query(`SELECT cover FROM settings_history WHERE at <= '${opts.asOf}'`)
    : await ctx.query("SELECT cover FROM settings");
  return {
    values: { cover: Number(rows.rows[0]?.cover ?? 7), mode: "auto", enabled: true },
    overrides: [{ entity: "SKU-1", parameter: "cover", value: 9 }]
  };
};

export const sampler: Sampler = (_ctx, { scenarios, entities, steps }) =>
  new Float64Array(scenarios * entities.length * steps);

export const policy: Policy = (batch: PolicyBatch) => {
  const { rows, historyLength } = batch.shape;
  const order = new Float64Array(rows);
  const stock = batch.state.stock;
  for (let i = 0; i < rows; i++) {
    if (Number.isNaN(stock[i])) throw new DecisionRowError("stock is not a number", i);
    order[i] = Math.max(0, batch.parameters.cover[i] - stock[i]) + historyLength * 0;
  }
  return { action: { order } };
};

export const businessLogic: BusinessLogic = (batch: BusinessLogicBatch) => ({
  state: {
    stock: batch.state.stock.map((s, i) => s + batch.action.order[i] - batch.inputs.demand[i])
  },
  outputs: { sold: Array.from(batch.inputs.demand) },
  schedule: { inbound: batch.action.order },
  scheduleLag: { inbound: new Float64Array(batch.shape.rows).fill(2) }
});

const columns: Columns = { stock: new Float64Array(3) };
const budgets: DecisionBudgets = { max_cells: 1_000_000, wall_seconds: 600 };
const row: number = new DecisionRowError("bad row", 2).row;

/** A backtest and a counterfactual replay, started the way a function starts them. */
export async function replay(math: OxyMathApi): Promise<number | null> {
  const window = { start: "2026-09-01", end: "2026-10-01" };
  const { runId } = await math.simulate("fbm", { mode: "backtest", window });
  await math.simulate("fbm", {
    mode: "backtest",
    window,
    parameters: { cover: 14 },
    candidates: [{ cover: 18 }]
  });
  const run = await math.run(runId);
  return run.backtest?.total?.[0]?.error_pct ?? null;
}

// @ts-expect-error a backtest replays a window
export const windowless: DecisionSimulateOptions = { mode: "backtest" };

export const evaluateLive: DecisionSimulateOptions = {
  mode: "evaluate",
  candidates: [],
  // @ts-expect-error `parameters` belong to a backtest
  parameters: {}
};

/** What `ctx.math.run` resolves to, read the way a function reads it. */
export function bestCandidate(run: DecisionRun): Record<string, number | boolean | string> | null {
  if (run.run.status !== "done" && run.run.status !== "partial") return null;
  const top = run.candidates.find((c) => c.role === "top");
  return top ? top.parameters : null;
}

/**
 * A candidate as the poll route shows it to a caller narrowed away from one of
 * the run's entities: its cross-entity aggregates withheld as `null`.
 */
export const withheld: DecisionCandidate = {
  ordinal: 1,
  role: "top",
  parameters: { cover: 14 },
  scenarios_scored: 4,
  score: null,
  metrics: null,
  vs_baseline: null
};

// @ts-expect-error a policy answers columns of numbers, not strings
export const badPolicy: Policy = () => ({ action: { order: ["1"] } });

// @ts-expect-error a batched export never receives a ctx
export const ctxPolicy: Policy = (_batch, ctx) => ({ action: { order: ctx } });

// @ts-expect-error a decision module reads only: its ctx has no oltp.exec
export const writes: CurrentParameters = async (ctx) => ctx.oltp.exec("DELETE FROM settings");

export const oltpRead: CurrentParameters = async (ctx) => {
  // @ts-expect-error a loader opens no app store: `ctx.oltp.query` always refuses there
  await ctx.oltp.query("SELECT 1");
  return null;
};

export const airhouseRead: CurrentParameters = async (ctx) => {
  // @ts-expect-error a loader opens no app store: `ctx.airhouse.query` always refuses there
  await ctx.airhouse.query("SELECT 1");
  return null;
};

// @ts-expect-error budgets name only what a run can lower
export const typo: DecisionBudgets = { maxCells: 1 };

// @ts-expect-error a DecisionRowError names its row
export const rowless = new DecisionRowError("no row");

export const used = [columns, budgets, row];
