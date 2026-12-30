/**
 * Amounts that follow from another one beside them. Clicks are few of the
 * times an ad was shown, sales are units at their price, and a cost is a part
 * of the sales. Drawn apart from each other they would tell of an ad with more
 * clicks than showings, or of a store that pays more wages than it sells.
 */

import { NO_PART, type Sum, sumOf } from "./sums.js";

/**
 * How much of the other amount: between two shares, at what a unit is sold for
 * or costs to buy, or as far as an order has got.
 */
export type Times = [low: number, high: number] | "price" | "cost" | "come" | "to come";

export interface Follows {
  /** The amount it is made from. */
  from: string;
  times: Times;
}

interface Rule {
  name: RegExp;
  /** The first of these that is there is what it is made from. */
  from: RegExp[];
  times: Times;
}

const UNITS = /^(net_)?(units|qty|quantity)(_(sold|ordered|shipped|promoted))?$/;
const PURCHASES = /^(purchases|orders|conversions)$/;
const CHECKS = /^(orders?|checks?|order_count|check_count|sales_orders|transactions|tickets)$/;
const HOURS = /^(labou?r_|total_)?hours$/;
const WORKED = /^((labou?r|total)_)?(hours|cost)$/;
const ON_HAND = /^(units_?|qty_?|quantity_?)?on_?hand(_(units|qty|quantity))?$/;
const SALES = [
  /^net_sales$/,
  /^gross_sales$/,
  /^sales$/,
  /^(total_)?(net_)?revenue$/,
  /^total_sales$/,
  /^((sub)?total|lines)(_amount)?$/
];
/** What goes off the sales, or comes on top of them. */
const SMALL =
  /fee|commission|freight|shipping|discount|refund|return|void|waste|comps|deduct|allowance|chargeback|tax|tip/;
const OTHER_AMOUNT = new RegExp(`^(?!.*(${SMALL.source})).*amount$`);
const ORDERED = [
  /^(units|qty|quantity)_ordered$/,
  /^(ordered|order)_(units|qty|quantity)$/,
  /^(units|qty|quantity)$/
];

/** Of what was ordered, some has come and the rest is still to come. */
const OF_ORDERS: Rule[] = [
  { name: /^units_on_partial/, from: [/^units_on_order$/], times: [0, 0.3] },
  { name: /^received_(value|cost|amount)$/, from: [/^ordered_value$/], times: "come" },
  { name: /received|delivered|fulfilled/, from: ORDERED, times: "come" },
  {
    name: /(^|_)(left|remaining|outstanding|on_order|to_come|open_(units|qty|quantity))$/,
    from: ORDERED,
    times: "to come"
  }
];

const RULES: Rule[] = [
  { name: /^clicks$/, from: [/^impressions$/], times: [0.004, 0.014] },
  // Who clicks comes to the site, some of them to the till, and about half of those buy.
  { name: /^sessions$/, from: [/^link_clicks$/, /^clicks$/], times: [0.8, 0.95] },
  { name: /^checkouts$/, from: [/^sessions$/, /^clicks$/], times: [0.12, 0.3] },
  { name: /cancel/, from: [/^units$/, /^orders$/, /^orders_/], times: [0.01, 0.07] },
  { name: PURCHASES, from: [/^checkouts$/], times: [0.4, 0.65] },
  { name: PURCHASES, from: [/^clicks$/, /^sessions$/], times: [0.07, 0.16] },
  { name: /^(total_|ad_)?(cost|spend)$/, from: [/^clicks$/], times: [0.25, 0.8] },
  { name: /^(exact|phrase|broad)_cost$/, from: [/^total_cost$/], times: [0.4, 0.95] },
  { name: UNITS, from: [PURCHASES], times: [1.02, 1.3] },
  { name: /^(net|gross)_sales$/, from: [/^sales$/], times: [0.93, 0.99] },
  { name: /^(budget|target|planned|forecast)_(net_)?sales$/, from: SALES, times: [0.92, 1.08] },
  { name: /(^|_)(sales|revenue)$/, from: [UNITS, PURCHASES], times: "price" },
  {
    name: /(ordered|purchase|received|billed)_(value|cost|amount)|^extended(_cost)?$/,
    from: [UNITS],
    times: "cost"
  },
  // A check in a shop comes to some fifteen or twenty dollars, for one guest or two.
  { name: CHECKS, from: SALES, times: [0.045, 0.07] },
  { name: /guest|covers/, from: [CHECKS], times: [1.2, 1.9] },
  { name: /^overtime_/, from: [WORKED, /^regular_hours$/], times: [0.01, 0.07] },
  { name: /^open_shifts$/, from: [HOURS], times: [0, 0.01] },
  // Of the orders to a firm few are open or went wrong, and most came in full and on time. What
  // came in full, in part and damaged is never more than what came.
  { name: /(open|draft|moved|late).*_count$/, from: [/^po_count$/], times: [0, 0.15] },
  { name: /(partial|damaged)_count$/, from: [/_po_count$/], times: [0, 0.05] },
  { name: /^open_pos_/, from: [/^open_\w+_count$/], times: [0, 0.4] },
  { name: /_po_count$/, from: [/^po_count$/], times: [0.4, 0.9] },
  { name: /(full|on_time)_count$/, from: [/_po_count$/], times: [0.7, 0.8] },
  // Some 25 cents of a dollar sold are wages.
  { name: HOURS, from: SALES, times: [0.011, 0.016] },
  { name: /labou?r_cost|wages/, from: [HOURS], times: [17, 21] },
  { name: /^(shifts|shifts_count|employees_worked|staff)$/, from: [HOURS], times: [0.14, 0.17] },
  { name: /profit|proceeds|contribution|net_income/, from: SALES, times: [0.14, 0.3] },
  { name: /cogs|food_cost|labou?r/, from: SALES, times: [0.27, 0.35] },
  { name: /budget$/, from: [/spend$/, /^(total_)?cost$/], times: [1.05, 1.6] },
  { name: /^(one_off|extra|bonus|support)_/, from: [/budget$/], times: [0, 0.15] },
  // Each of two platforms gets about half of what is spent on ads.
  { name: /_spend$/, from: [/^spend$/], times: [0.4, 0.5] },
  { name: /spend|marketing/, from: SALES, times: [0.05, 0.12] },
  {
    name: SMALL,
    from: [/^gross_(sales|revenue)$/, ...SALES, OTHER_AMOUNT],
    times: [0.03, 0.1]
  },
  { name: /dine_?in|takeout|pickup/, from: SALES, times: [0.3, 0.4] },
  // Most is sold in the store, a part is delivered, and other ways to sell come on top.
  { name: /in_store/, from: SALES, times: [0.78, 0.86] },
  { name: /deliver/, from: SALES, times: [0.15, 0.28] },
  { name: /(?<!net|gross|total)_sales$/, from: SALES, times: [0.02, 0.07] },
  // `quantityonhand` in one table is `on_hand_units` in the next.
  { name: ON_HAND, from: [ON_HAND], times: [1, 1] },
  { name: /available/, from: [/on_?hand/], times: [0.82, 1] },
  { name: /age_\d+_(to|plus)/, from: [/available/, /on_?hand/], times: [0, 0.25] },
  { name: /^(ss|safety)(_|$)/, from: [/^units$/], times: [0.3, 0.5] }
];

/** `sales_online` and `overtime_hours` are parts of `sales` and `hours`. */
function wholeOf(name: string, all: string[]): string | undefined {
  const wholes = all.filter((other) => {
    if (other.length < 4) return false;
    const [before, after] = [`${other}_`, `_${other}`];
    if (name.startsWith(before)) return !NO_PART.test(name.slice(before.length));
    return name.endsWith(after) && !NO_PART.test(name.slice(0, -after.length));
  });
  return wholes.sort((a, b) => b.length - a.length || (a < b ? -1 : 1))[0];
}

/** What is known of the amounts beside one another. */
export interface Beside {
  /** They are amounts of records, such as orders. */
  ofRecords: boolean;
  /** Are both of one sort: stock, or something that sells by the day? */
  alike(one: string, other: string): boolean;
  /** The amounts of each table. */
  tables: Array<ReadonlySet<string>>;
}

/** What `name` may be made from, where one of `all` amounts beside it says so: the plainest first. */
function* waysOf(name: string, all: string[], { ofRecords, alike }: Beside): Generator<Follows> {
  const mine = new Set(name.split("_"));
  /** What shares more words with the name goes first: `store_available` is a part of `store_on_hand`. */
  const shared = (other: string): number =>
    other.split("_").filter((word) => mine.has(word)).length;
  const others = all.filter((other) => other !== name);
  others.sort((a, b) => shared(b) - shared(a) || (a < b ? -1 : 1));
  for (const { name: says, from, times } of ofRecords ? [...OF_ORDERS, ...RULES] : RULES) {
    if (!says.test(name)) continue;
    for (const one of from) {
      const found = others.find((other) => one.test(other));
      if (found) yield { from: found, times };
    }
  }
  const whole = wholeOf(
    name,
    others.filter((other) => alike(name, other))
  );
  // Nearly all shifts are `shifts_with_break`.
  if (whole) yield { from: whole, times: name.includes("_with_") ? [0.93, 1] : [0.15, 0.6] };
}

/** What an amount is made from; one that is made from nothing is not in the plan. */
export type Plan = Map<string, Follows | Sum>;

export const isSum = (made: Follows | Sum): made is Sum => "plus" in made;

const partsOf = (made: Follows | Sum | undefined): string[] => {
  if (!made) return [];
  return isSum(made) ? [...made.plus, ...made.minus] : [made.from];
};

/**
 * What each of some amounts is made from. Where the rules would go round in
 * a circle, the first name of it stands by itself and the others follow.
 */
export function planOf(names: Iterable<string>, beside: Beside): Plan {
  const all = [...names].sort();
  const plan: Plan = new Map();
  const leadsTo = (from: string, name: string): boolean =>
    from === name || partsOf(plan.get(from)).some((part) => leadsTo(part, name));
  const add = (name: string, ways: Iterable<Follows | Sum>): void => {
    for (const way of ways) {
      if (partsOf(way).some((part) => leadsTo(part, name))) continue;
      plan.set(name, way);
      return;
    }
  };
  const lastFirst = [...all].reverse();
  // What adds up comes first: its parts must not be told from it.
  for (const name of lastFirst) {
    const sum = sumOf(name, all, beside.tables);
    if (sum) add(name, [sum]);
  }
  for (const name of lastFirst) if (!plan.has(name)) add(name, waysOf(name, all, beside));
  return plan;
}
