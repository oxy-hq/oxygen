/**
 * Tables of an app's own that hold the lines of another one: a bill has a few
 * lines, counted from one, and what they cost comes to what the bill says.
 */

import { below, seedOf, stir } from "./chance.js";
import { HOLDS_LINES, PLACE } from "./row-grain.js";
import { singular } from "./things.js";
import type { TableShape } from "./world.js";

export type Row = Record<string, unknown>;

export interface Line {
  /** The row of the bill it is on. */
  bill: Row;
  /** Its place on the bill, from 1. */
  place: number;
  /** What it costs, in cents. */
  cents: number;
}

const MOST_LINES = 4;
const LINES_COME_TO = /^(lines|items|sub_?total)(_total|_amount)?(_cents)?$/;
const TOTAL = /(^|_)total(_|$)/;
/** What a bill adds to its lines. */
const BESIDE = /(^|_)(tax|tip|gratuity|shipping|freight|delivery|fee|surcharge)s?(_|$)/;

/** What the lines of a bill come to, in cents: nothing when the bill does not say. */
function linesComeTo(bill: Row): number {
  const sum = (says: RegExp): number =>
    Object.entries(bill)
      .filter(([name, value]) => says.test(name) && typeof value === "number")
      .reduce((so, [name, value]) => so + (value as number) * (/_cents$/.test(name) ? 1 : 100), 0);
  return Math.round(sum(LINES_COME_TO) || sum(TOTAL) - sum(BESIDE));
}

function linesOf(bill: Row, seed: number): Line[] {
  const many = 1 + below(MOST_LINES, seed);
  const parts = Array.from({ length: many }, (_, at) => 2 + below(6, stir(seed, at)));
  const all = parts.reduce((sum, part) => sum + part, 0);
  const total = linesComeTo(bill);
  let so = 0;
  return parts.map((part, at) => {
    const before = Math.round((total * so) / all);
    so += part;
    return { bill, place: at + 1, cents: Math.round((total * so) / all) - before };
  });
}

/** The table whose rows have their lines in this one, by its name where it points at several. */
export function billsOf({ name, references, primaryKey }: TableShape): string | undefined {
  // A key of a bill and an item has no room for a second line of that item.
  const isRoomy = primaryKey.length < 2 || primaryKey.some((column) => PLACE.test(column));
  if (!HOLDS_LINES.test(name) || !isRoomy) return undefined;
  const tables = [...new Set(references.map(({ table }) => table))];
  return tables.length > 1 ? tables.find((one) => name.startsWith(`${singular(one)}_`)) : tables[0];
}

/** The lines `table` holds of all these bills, one bill after the other. */
export function linesFor(table: string, bills: Row[]): Line[] {
  const seed = seedOf(`lines|${table}`);
  return bills.flatMap((bill, at) => linesOf(bill, stir(seed, at)));
}
