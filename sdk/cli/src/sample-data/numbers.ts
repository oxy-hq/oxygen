/** The number a column holds in each row: believable for what the row is about. */

import { type Amount, amountOf, outOfCents } from "./amounts.js";
import type { Book } from "./book.js";
import { between, seedOf, stir } from "./chance.js";
import type { Column, Columns } from "./columns.js";
import { daysBetween, daysSince } from "./dates.js";
import { type Describing, describingMaker } from "./describing.js";
import { type Maker, type Making, statesOf } from "./making.js";
import { unitOf } from "./measures.js";
import type { Link } from "./row-shape.js";
import { saidParts } from "./said-sums.js";
import { cents } from "./sizes.js";
import type { Groups } from "./totals.js";
import { windowOf } from "./windows.js";

type Numbers = Maker<number | null>;

// ---- amounts

/** The book an amount is read in, and for which of its groups. */
interface Place {
  book: Book;
  groups: Groups;
  /** The group of each row; -1 when the book has none for it. */
  group: Maker<number>;
}

/** Whose amount a row tells: a budget is the whole campaign's, also on the rows of its ads. */
function holdersOf(stem: string, book: Book, { shape, everywhere: { things } }: Making): Link[] {
  if (stem !== "budget") return shape.about;
  const named = [...shape.about, ...shape.links.values()].filter(
    ({ role, thing }) => things.kind(thing) === "campaign" && book.partOf(role) >= 0
  );
  // A campaign has several ads, so there are fewer of them.
  const [campaign] = named.sort((a, b) => things.count(a.thing) - things.count(b.thing));
  return campaign ? [campaign] : shape.about;
}

function placeOf(stem: string, making: Making): Place {
  const book = making.book(stem);
  const holders = holdersOf(stem, book, making);
  const groups = book.groups(holders);
  const numbers = new Map(groups.keys.map((key, at) => [key.join(), at]));
  const parts = holders.map(({ role }) => making.keys.things.get(role) as Int32Array);
  // Each day has the same things in the same order.
  const at = Int32Array.from(
    making.keys.about,
    (_, row) => numbers.get(parts.map((part) => part[row]).join()) ?? -1
  );
  return { book, groups, group: (row) => at[row % at.length] as number };
}

/** An amount that adds up: read out of the book, so that it agrees with every other table. */
function amountMaker(amount: Amount, making: Making): Numbers {
  const { stem, eachDay, statistic, planned, unit, back } = amount;
  const { book, groups, group } = placeOf(stem, making);
  const window = windowOf(amount, making, book.ofRecords);
  // A plan, or a middle or a peak of an amount, is near what is usual for the row.
  if (planned || (statistic !== undefined && !(eachDay && statistic === 1))) {
    const usual = book.usually(stem, groups);
    const seed = seedOf(`${planned ? "plan" : "middle"}|${stem}|${back}`);
    return (row) => {
      const [first, last] = window(row);
      const days = book.ofRecords || eachDay ? 1 : last - first + 1;
      const value = (usual[group(row)] ?? 0) * days * (statistic ?? 1);
      return Math.round(value * between(0.94, 1.1, stir(seed, group(row))));
    };
  }
  const total = book.total(stem, groups);
  const cut = eachDay || unit === "money" || unit === "hours" ? cents : Math.round;
  return (row) => {
    const [first, last] = window(row);
    // Nothing is known of the time before the first day.
    if (last < making.everywhere.calendar.since) return null;
    if (group(row) < 0) return 0;
    const sum = total(group(row), first, last);
    return cut(eachDay ? sum / (last - first + 1) : sum);
  };
}

// ---- the price on a line

/** Money is kept as it is, or in whole cents. */
const numberIn = (columns: Columns, names: string[]): Column | undefined =>
  names
    .flatMap((name) => [columns.get(name), columns.get(`${name}_cents`)])
    .find((one) => one?.kind === "number");

const COMES_TO = ["extended", "extended_price", "extended_cost", "line_total", "amount", "sales"];
const SO_MANY = ["qty", "quantity", "units", "shipped_qty", "qty_shipped", "units_ordered"];
const AT_EACH = ["unit_price", "unit_cost", "price_per_unit", "cost_per_unit", "rate", "price"];

/** So many, at so much each, come to so much: three columns that anybody can check by hand. */
function lineIn(columns: Columns): Record<"units" | "price" | "amount", Column> | undefined {
  const [units, price, amount] = [SO_MANY, AT_EACH, COMES_TO].map((one) => numberIn(columns, one));
  return units && price && amount && { units, price, amount };
}

/** The price on a line is what fits the amount. */
function priceOfLine(column: Column, making: Making): Numbers | undefined {
  const line = lineIn(making.table.columns);
  if (line?.price !== column) return undefined;
  const isInCents = [column, line.amount].map(({ name }) => name.endsWith("_cents"));
  if (isInCents[0] !== isInCents[1]) return undefined;
  const round = isInCents[0] ? Math.round : cents;
  const [amount, units] = [numberMaker(line.amount, making), numberMaker(line.units, making)];
  return (row) => {
    const many = units(row);
    return many ? round((amount(row) ?? 0) / many) : null;
  };
}

/** The number of `column` in each row, on its own or in the `sums` it is a part of. */
export function numberMaker(column: Column, making: Making, sums: Column[] = []): Numbers {
  const told = making.told?.get(column.name);
  if (told) return (row) => told[row] as number;
  // Two that are said to be parts of each other are no sums.
  const parts = sums.includes(column) ? [] : saidParts(column, making.table.columns);
  if (parts.length) {
    const makers = parts.map((part) => numberMaker(part, making, [...sums, column]));
    return (row) => cents(makers.reduce((sum, make) => sum + (make(row) ?? 0), 0));
  }
  const following =
    priceOfLine(column, making) ?? daysSince(column, making) ?? daysBetween(column, making);
  if (following) return following;
  const whole = outOfCents(column);
  if (whole) {
    const money = numberMaker(whole, making);
    return (row) => Math.round((money(row) ?? 0) * 100);
  }
  const amount = amountOf(column, making.table);
  if (!amount) return describingMaker(column, unitOf(column) as Describing, making);
  const make = amountMaker(amount, making);
  // Nothing has been received of an order before it comes.
  const state = /(^|_)receipts?(_count)?$/.test(column.name) ? statesOf(making) : undefined;
  return state ? (row) => (state(row) === "none" ? 0 : make(row)) : make;
}
