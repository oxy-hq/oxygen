// Radish kitchen staffing, the decision module `radish.decision.yml` names: every export
// typed against `@oxy-hq/sdk/decision`. `radish.decision.js` is this file by hand as ESM
// (the Rust tests have no bundler); `radish.rs` mirrors it in Rust. Keep all three in step.
//
// Stub data, not Radish's: three store sizes, a daily sine for orders and a fixed no-show
// pattern, deterministic in (scenario, store, hour), so every run can be checked by hand.

import type {
  BusinessLogic,
  CurrentParameters,
  InitialState,
  Policy,
  Sampler
} from "@oxy-hq/sdk/decision";

/** Orders per hour at a store's mean, by store index (mod 3). */
const BASE = [30, 45, 20];
const ORDER_VALUE = 18;
const HOURLY_WAGE = 22;
const ORDERS_PER_STAFF_HOUR = 15;

/** Hourly orders: a daily sine around the store's base, plus a little per scenario. */
export function ordersAt(scenario: number, store: number, hour: number): number {
  const base = BASE[store % 3] ?? 0;
  return base * (1 + 0.5 * Math.sin((2 * Math.PI * (hour % 24)) / 24)) + (scenario % 5);
}

/** One rostered person misses the shift on a fixed pattern. */
export function noShowsAt(scenario: number, store: number, hour: number): number {
  return (hour + 3 * scenario + store) % 11 === 0 ? 1 : 0;
}

export const initialState: InitialState = (_ctx, stores) => {
  const lastDay = (store: number) =>
    Array.from({ length: 24 }, (_, h) => ordersAt(0, store, h));
  return {
    state: {
      staff_rostered: stores.map(() => 3),
      backlog: stores.map(() => 0)
    },
    attributes: {
      order_value: stores.map(() => ORDER_VALUE),
      hourly_wage: stores.map(() => HOURLY_WAGE),
      orders_per_staff_hour: stores.map(() => ORDERS_PER_STAFF_HOUR)
    },
    history: {
      served: stores.map((_, e) => lastDay(e)),
      orders_observed: stores.map((_, e) => lastDay(e))
    }
  };
};

export const currentParameters: CurrentParameters = () => ({
  values: { staff_per_100_orders: 4, min_staff: 2 }
});

export const sampler: Sampler = (_ctx, { input, entities, scenarios, steps }) => {
  const at = input === "orders" ? ordersAt : noShowsAt;
  const out = new Float64Array(scenarios * entities.length * steps);
  let i = 0;
  for (let s = 0; s < scenarios; s++) {
    for (let e = 0; e < entities.length; e++) {
      for (let t = 0; t < steps; t++) out[i++] = at(s, e, t);
    }
  }
  return out;
};

/** Staff for the busiest hour of the last day: `staff_per_100_orders` per 100 of its orders. */
export const staffingPolicy: Policy = ({ shape, history, known, parameters }) => {
  const len = shape.historyLength;
  const window = history.orders_observed;
  const real = known.history;
  const perHundred = parameters.staff_per_100_orders;
  const minStaff = parameters.min_staff;
  if (!window || !real || !perHundred || !minStaff) throw new Error("radish: missing columns");
  const staff = new Float64Array(shape.rows);
  for (let r = 0; r < shape.rows; r++) {
    let peak = 0;
    for (let k = len - (real[r] ?? 0); k < len; k++) peak = Math.max(peak, window[r * len + k] ?? 0);
    staff[r] = Math.max(minStaff[r] ?? 0, Math.ceil(((perHundred[r] ?? 0) * peak) / 100));
  }
  return { action: { staff } };
};

/** Serve up to capacity; what is left carries to the next hour as backlog. */
export const businessLogic: BusinessLogic = ({ shape, state, action, inputs, attributes }) => {
  const { backlog } = state;
  const { staff } = action;
  const { orders, no_shows } = inputs;
  const perStaff = attributes.orders_per_staff_hour;
  if (!backlog || !staff || !orders || !no_shows || !perStaff) {
    throw new Error("radish: missing columns");
  }
  const n = shape.rows;
  const next = { staff_rostered: new Float64Array(n), backlog: new Float64Array(n) };
  const out = {
    served: new Float64Array(n),
    orders_observed: new Float64Array(n),
    wait_minutes: new Float64Array(n),
    labor_hours: new Float64Array(n),
    unserved: new Float64Array(n)
  };
  for (let r = 0; r < n; r++) {
    const onShift = Math.max((staff[r] ?? 0) - (no_shows[r] ?? 0), 0);
    const capacity = onShift * (perStaff[r] ?? 0);
    const demand = (orders[r] ?? 0) + (backlog[r] ?? 0);
    const served = Math.min(demand, capacity);
    const left = demand - served;
    next.staff_rostered[r] = staff[r] ?? 0;
    next.backlog[r] = left;
    out.served[r] = served;
    out.orders_observed[r] = orders[r] ?? 0;
    out.wait_minutes[r] = left > 0 ? (left / Math.max(capacity, 1)) * 60 : 0;
    out.labor_hours[r] = onShift;
    out.unserved[r] = left;
  }
  return { state: next, outputs: out };
};
