// `radish.decision.ts` by hand as ESM, as `oxyc publish` would bundle it to
// `functions/radish.decision.js`. Keep it in step with the .ts and with `radish.rs`.

const BASE = [30, 45, 20];
const ORDER_VALUE = 18;
const HOURLY_WAGE = 22;
const ORDERS_PER_STAFF_HOUR = 15;

export function ordersAt(scenario, store, hour) {
  const base = BASE[store % 3] ?? 0;
  return base * (1 + 0.5 * Math.sin((2 * Math.PI * (hour % 24)) / 24)) + (scenario % 5);
}

export function noShowsAt(scenario, store, hour) {
  return (hour + 3 * scenario + store) % 11 === 0 ? 1 : 0;
}

export const initialState = (_ctx, stores) => {
  const lastDay = (store) => Array.from({ length: 24 }, (_, h) => ordersAt(0, store, h));
  return {
    state: {
      staff_rostered: stores.map(() => 3),
      backlog: stores.map(() => 0),
    },
    attributes: {
      order_value: stores.map(() => ORDER_VALUE),
      hourly_wage: stores.map(() => HOURLY_WAGE),
      orders_per_staff_hour: stores.map(() => ORDERS_PER_STAFF_HOUR),
    },
    history: {
      served: stores.map((_, e) => lastDay(e)),
      orders_observed: stores.map((_, e) => lastDay(e)),
    },
  };
};

export const currentParameters = () => ({
  values: { staff_per_100_orders: 4, min_staff: 2 },
});

export const sampler = (_ctx, { input, entities, scenarios, steps }) => {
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

export const staffingPolicy = ({ shape, history, known, parameters }) => {
  const len = shape.historyLength;
  const window = history.orders_observed;
  const real = known.history;
  const perHundred = parameters.staff_per_100_orders;
  const minStaff = parameters.min_staff;
  const staff = new Float64Array(shape.rows);
  for (let r = 0; r < shape.rows; r++) {
    let peak = 0;
    for (let k = len - real[r]; k < len; k++) peak = Math.max(peak, window[r * len + k]);
    staff[r] = Math.max(minStaff[r], Math.ceil((perHundred[r] * peak) / 100));
  }
  return { action: { staff } };
};

export const businessLogic = ({ shape, state, action, inputs, attributes }) => {
  const { backlog } = state;
  const { staff } = action;
  const { orders, no_shows } = inputs;
  const perStaff = attributes.orders_per_staff_hour;
  const n = shape.rows;
  const next = { staff_rostered: new Float64Array(n), backlog: new Float64Array(n) };
  const out = {
    served: new Float64Array(n),
    orders_observed: new Float64Array(n),
    wait_minutes: new Float64Array(n),
    labor_hours: new Float64Array(n),
    unserved: new Float64Array(n),
  };
  for (let r = 0; r < n; r++) {
    const onShift = Math.max(staff[r] - no_shows[r], 0);
    const capacity = onShift * perStaff[r];
    const demand = orders[r] + backlog[r];
    const served = Math.min(demand, capacity);
    const left = demand - served;
    next.staff_rostered[r] = staff[r];
    next.backlog[r] = left;
    out.served[r] = served;
    out.orders_observed[r] = orders[r];
    out.wait_minutes[r] = left > 0 ? (left / Math.max(capacity, 1)) * 60 : 0;
    out.labor_hours[r] = onShift;
    out.unserved[r] = left;
  }
  return { state: next, outputs: out };
};
