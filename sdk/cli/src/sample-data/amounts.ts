/**
 * Which columns hold an amount: something of which ten a day are seventy a
 * week, and of which the stores' add up to the company's.
 */

import type { Column, Columns } from "./columns.js";
import {
  type Adding,
  adds,
  type Back,
  daysSaid,
  eachDayIn,
  earlierIn,
  isLevel,
  spanOf,
  statisticOf,
  unitOf
} from "./measures.js";
import { partsIn } from "./sums.js";
import { plainName } from "./things.js";

export interface Amount {
  /** What it is an amount of, without its span and its statistic: `units` of `units_30d`. */
  stem: string;
  unit: Adding;
  /** The days it covers, when its name or its description says so. */
  days?: number;
  /** How long before today it ends: `sales_last_year`, `units_prior_30d`. */
  back: Back;
  /** How much there is at one moment, such as stock: it adds up over things, never over days. */
  level: boolean;
  /** What one day of its span has, not all of it. */
  eachDay: boolean;
  /** A middle or a peak of single days, and how far above the usual day it lies. */
  statistic?: number;
  /** What was planned, not what came to be. */
  planned: boolean;
}

/** Days a number without a day is taken over, when nothing says how many. */
export const USUAL_SPAN = 30;
/** The peak of a year is the best of its months, not of the year. */
const LONG_SPAN = 90;

const PLAN = /budget|target|forecast|plan(ned)?(_|$)|goal|benchmark|quota/;
/** A table of nothing but plans, such as `budgets`. */
const PLANS = /(budget|target|forecast|plan|goal|quota)s?$/;

/** Is the whole table a plan? One that keeps a budget beside what was spent is not. */
const ofPlans = ({ name, columns }: AmountsOf): boolean =>
  PLANS.test(name.toLowerCase()) && ![...columns.keys()].some((column) => PLAN.test(column));

/** The table a column is in, as far as it says what the column holds. */
export interface AmountsOf {
  name: string;
  columns: Columns;
}

const COUNTED = /(^|_)(qty|quantity)(_prev)?$/;
/** `calls_n` is a column beside the measure `calls`: how many there were. */
const OF_NUMBER = /_n$/;
/** What was done, and not what there is. */
const NOT_THERE = /sold|ship|order|receiv|return|cancel|demand|charged|recommend/;

/** A table with a `snapshot_date` tells how much there was on each day, not how much came or went. */
const isCounted = (name: string, { columns }: AmountsOf): boolean =>
  columns.has("snapshot_date") && COUNTED.test(name) && !NOT_THERE.test(name);

/** A total of what lies there is one as well. */
const isTotalOfLevels = (name: string, { columns }: AmountsOf): boolean =>
  partsIn(name, new Set(columns.keys())).some(isLevel);

/** What `usual_30d` is thirty days of: the name says nothing but the time. */
const PLAIN: Record<Adding, string> = {
  money: "sales",
  units: "units",
  count: "count",
  views: "views",
  hours: "hours",
  people: "people"
};

/** Other names of one amount: what sells is what is asked for. */
function stemFor(stem: string, unit: Adding): string {
  const isUnits = unit === "units";
  if (stem === "" || (isUnits && /^(demand|consumption|qty|quantity)$/.test(stem))) {
    return PLAIN[unit];
  }
  if (isUnits && /^((qty|quantity)_)?on_order$/.test(stem)) return "units_on_order";
  return stem.replace(/^(ordered|received)_(cost|amount)$/, "$1_value");
}

/** `total_cents` is `total`, kept in whole cents; `undefined` for any other column. */
export function outOfCents(column: Column): Column | undefined {
  if (!/_cents$/.test(column.name)) return undefined;
  const name = column.name.replace(/_cents$/, "");
  const isMoney = /^(money|price|wage|check)$/.test(unitOf({ name, says: column.says }));
  return { ...column, name: isMoney ? name : `${name}_amount` };
}

/** The amount `column` of `table` holds; `undefined` when it holds something that never adds up. */
export function amountOf(one: Column, table: AmountsOf): Amount | undefined {
  if (one.kind !== "number") return undefined;
  const { name, says, covers } = outOfCents(one) ?? one;
  const column = { ...one, name: plainName(name).replace(OF_NUMBER, "") };
  const unit = unitOf({ name: column.name, says });
  if (!adds(unit)) return undefined;
  const measured = covers.size === 1 ? [...covers][0] : undefined;
  const { stem: spanless, days = daysSaid(says) ?? measured } = spanOf(column.name);
  const { stem: timeless, back } = earlierIn(spanless);
  const { stem: whole, found: eachDay } = eachDayIn(timeless, says);
  const { stem, factor, found } = statisticOf(whole);
  const isLong = found && !eachDay && days !== undefined && days >= LONG_SPAN;
  const plainStem = stemFor(stem, unit);
  return {
    stem: plainStem,
    unit,
    days: isLong ? USUAL_SPAN : days,
    back,
    level:
      isLevel(column.name) ||
      isLevel(plainStem) ||
      isCounted(column.name, table) ||
      isTotalOfLevels(column.name, table),
    eachDay,
    statistic: found ? factor : undefined,
    planned: PLAN.test(column.name.toLowerCase()) || ofPlans(table)
  };
}
