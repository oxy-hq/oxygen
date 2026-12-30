/** What the value of a cell may be made from: the row, the table it is in, and the whole model. */

import type { Book } from "./book.js";
import type { Calendar } from "./calendar.js";
import { type Seed, seedOf, stir } from "./chance.js";
import type { Looks } from "./codes.js";
import type { Column } from "./columns.js";
import { rolesOf } from "./owners.js";
import { recordIn, type State, stateOf } from "./records.js";
import type { RowKeys } from "./row-keys.js";
import type { Described, Every, Known, RowShape } from "./row-shape.js";

/** What every table of one world shares. */
export interface Everywhere extends Known {
  looks: Looks;
  calendar: Calendar;
  /** The money the business counts in, such as `USD`. */
  currency: string;
}

/** One table while its values are made. */
export interface Making {
  table: Described;
  shape: RowShape;
  keys: RowKeys;
  everywhere: Everywhere;
  /** The book that holds the amount `stem` of the table. */
  book(stem: string): Book;
  /** Column → its values, where something else has decided them: what a bill says of its lines. */
  told?: ReadonlyMap<string, unknown[]>;
}

/** The value of a column in one row. */
export type Maker<T = unknown> = (row: number) => T;

/**
 * The seed of each row for `what` of `column`: it follows from the things the
 * column tells of and, when asked, the day; never from the table. The things
 * are taken in order of their roles, so two tables that list them differently
 * agree. What hangs on no thing hangs on the day, or all rows would say the same.
 */
export function seeds(
  { shape, keys, everywhere }: Making,
  column: Column,
  what: string,
  { day = false }: { day?: boolean } = {}
): Maker<Seed> {
  const chosen = rolesOf(column, shape, everywhere.things).sort();
  const base = seedOf(`${what}|${chosen.join("+")}`);
  const parts = chosen.flatMap((role) => keys.things.get(role) ?? []);
  const days = day || !chosen.length ? keys.days : undefined;
  return (row) => {
    let seed = base;
    for (const part of parts) seed = stir(seed, part[row] as number);
    return days ? stir(seed, days[row] as number) : seed;
  };
}

/** How far the record of each row has got; `undefined` where a row is about none. */
export function statesOf({ shape, keys, everywhere }: Making): Maker<State> | undefined {
  const { things, calendar } = everywhere;
  const record = shape.about[recordIn(shape.about, things)];
  const its = record && keys.things.get(record.role);
  const { made } = keys;
  if (!record || !its || !made) return undefined;
  const age = (row: number): number => calendar.today - (made[row % made.length] as number);
  return (row) => stateOf(record.thing, its[row] as number, age(row));
}

/** How long the time is that each row with a day stands for: that day, its week or its month. */
export function everyOfRow({ shape, keys }: Making): Maker<Every> {
  const usual = shape.day?.every ?? "day";
  return (row) => {
    const kind = keys.kind?.[row];
    const every = kind === undefined ? undefined : shape.kinds?.every[kind];
    return every && every !== "day" ? every : usual;
  };
}

/** What may be so on one day and not on the next; anything else belongs to the thing for good. */
export const CHANGES =
  /status|state$|stage|phase|flag|alert|action|reason|change|note|stock|available|complete|late$|(^|_)(open|out|low|over|under|empty|missing|stale|due|short|risk|paused|blocked)(_|$)/;

/** The number of the thing `column` names in each row; `undefined` when it names none. */
export function thingIn({ shape, keys }: Making, column: Column): Int32Array | undefined {
  const link = shape.links.get(column.name);
  return link && keys.things.get(link.role);
}
