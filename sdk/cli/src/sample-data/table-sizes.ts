/** The tables of a model by what their rows are about, and the amounts that two of them both tell of. */

import { type Amount, amountOf } from "./amounts.js";
import type { Described, Link, RowShape } from "./row-shape.js";
import type { Things } from "./things.js";

/** A table and what its rows stand for. */
export interface Shaped {
  table: Described;
  shape: RowShape;
}

/** A table by the amounts it tells of. */
export interface AmountTable {
  /** The columns that add up, by name. */
  columns: Map<string, Amount>;
  /** By what they are amounts of. */
  stems: Map<string, Amount>;
  dated: boolean;
  /** What its rows name beside what they are about. */
  beside: Link[];
}

/** All the tables about the same things. */
export interface Sized {
  key: string;
  about: Link[];
  tables: AmountTable[];
}

/** The number of telling words in the name of an amount: `net_sales` has two, `total_cost` one. */
const wordsIn = (stem: string): number =>
  stem.split("_").filter((word) => !/^(total|cad|usd|eur|gbp|of|the|\d+)$/.test(word)).length;

export const keyOf = (about: Link[]): string =>
  about
    .map(({ role, thing }) => `${role}=${thing}`)
    .sort()
    .join("+");

export function amountsOf({ table, shape }: Shaped): AmountTable {
  const columns = new Map<string, Amount>();
  for (const column of table.columns.values()) {
    const amount = amountOf(column, table);
    if (amount) columns.set(column.name, amount);
  }
  const stems = new Map([...columns.values()].map((amount) => [amount.stem, amount]));
  const own = new Set(shape.about.map(({ role }) => role));
  const beside = [...shape.links.values()].filter(({ role }) => !own.has(role));
  return { columns, stems, dated: shape.day !== undefined, beside };
}

const sameAmount = (a: Amount | undefined, b: Amount | undefined): boolean =>
  a !== undefined && b !== undefined && a.unit === b.unit && a.level === b.level;

/** What happened; a plan or an average of the same name proves nothing. */
function happened({ stems }: AmountTable, stem: string): Amount | undefined {
  const amount = stems.get(stem);
  return amount?.planned || amount?.statistic !== undefined ? undefined : amount;
}

/** The amounts two tables both tell of, when that is plain enough. */
function sameIn(one: AmountTable, other: AmountTable): string[] {
  const stems = [...one.stems.keys()].filter((stem) =>
    sameAmount(happened(one, stem), happened(other, stem))
  );
  const names = [...one.columns].filter(
    ([name, { stem }]) => stems.includes(stem) && other.columns.has(name)
  );
  return names.length > 1 || stems.some((stem) => wordsIn(stem) > 1) ? stems : [];
}

export const isOfRecords = (about: Link[], things: Things): boolean =>
  about.some(({ thing }) => things.kind(thing) === "record");

/** The amounts that are plainly the same in tables of the two sizes. */
export function alikeIn(a: Sized, b: Sized, things: Things): Set<string> {
  const [aIsRecord, bIsRecord] = [isOfRecords(a.about, things), isOfRecords(b.about, things)];
  const found = a.tables.flatMap((one) =>
    b.tables
      // One order a week tells nothing of each day: orders and days have no book in common.
      .filter((other) => !(one.dated && bIsRecord) && !(other.dated && aIsRecord))
      .flatMap((other) => sameIn(one, other))
  );
  return new Set(found);
}
