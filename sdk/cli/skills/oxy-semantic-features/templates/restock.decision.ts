// The module of restock.decision.yml. `initialState` reads today's stock once per run;
// `reorderPolicy` is pure and runs once per simulated day over a batch of rows
// (candidates × scenarios × items).
import type { CurrentParameters, InitialState, Policy } from "@oxy-hq/sdk/decision";

// `inventory_snapshots` holds each item's position per day, so a backtest can read the
// stock as it was. Answer in the order of `items`.
export const initialState: InitialState = async (ctx, items, opts) => {
  const asOf = (opts?.asOf ?? new Date().toISOString()).slice(0, 10);
  const { rows } = await ctx.query(`
    SELECT item_id, on_hand, open_order_units, open_order_due_in_days,
           lead_days, case_pack, unit_margin, holding_cost
    FROM inventory_snapshots
    WHERE snapshot_date = '${asOf}'
  `);
  const byItem = new Map(rows.map((r) => [String(r.item_id), r]));
  const read = (column: string) =>
    items.map((item) => {
      const value = byItem.get(item)?.[column];
      // A missing item must not pass for one with no stock.
      if (value === null || value === undefined) throw new Error(`no ${column} for an item`);
      return Number(value);
    });
  return {
    state: { on_hand: read("on_hand"), cum_demand: items.map(() => 0) },
    attributes: {
      open_units: read("open_order_units"), // already ordered, not yet here
      open_due: read("open_order_due_in_days"), // 0 = today
      lead_days: read("lead_days"), // whole days, at least 1
      case_pack: read("case_pack"),
      unit_margin: read("unit_margin"),
      holding_cost: read("holding_cost") // per unit per day
    }
  };
};

// The settings in use today, the baseline every candidate is compared with. `null` takes
// the file's defaults; an app that keeps them passes `ctx.math.optimize`'s `parameters`.
export const currentParameters: CurrentParameters = () => null;

export const reorderPolicy: Policy = ({ t, shape, state, attributes, parameters, forecast }) => {
  const order = new Float64Array(shape.rows);
  const openArrival = new Float64Array(shape.rows);
  const steps = shape.forecastSteps;

  for (let r = 0; r < shape.rows; r++) {
    // The forecast has one row per item, shared by every candidate and scenario.
    const item = r % shape.entities;
    // Add up the point forecast, never the daily percentiles. Past the horizon, repeat
    // the last week.
    const expected = (days: number) => {
      let sum = 0;
      for (let d = 1; d <= days; d++) {
        let at = t + d;
        while (at >= steps) at -= 7;
        sum += forecast.demand[item * steps + at];
      }
      return sum;
    };

    const { open_units, open_due, lead_days, case_pack } = attributes;
    openArrival[r] = t === open_due[r] ? open_units[r] : 0;

    // What is here and on its way, less today's expected sales: the policy decides in the
    // morning, before the day sells.
    const open = t <= open_due[r] ? open_units[r] : 0;
    const position = state.on_hand[r] + state.in_transit[r] + open;
    const today = forecast.demand[item * steps + t];
    const lead = lead_days[r];
    const safety = (parameters.safety_days[r] * expected(7)) / 7;

    const reorderAt = today + expected(lead) + safety;
    if (position <= reorderAt) {
      const target = today + expected(lead + parameters.cover_days[r]) + safety;
      const pack = Math.max(1, case_pack[r]);
      order[r] = Math.ceil(Math.max(0, target - position) / pack) * pack;
    }
  }
  return { action: { order, open_arrival: openArrival } };
};
