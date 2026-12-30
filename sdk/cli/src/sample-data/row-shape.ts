/**
 * What one row of a table stands for: an item, an item in a store on a day, a
 * line of an order.
 */

import { USUAL_SPAN } from "./amounts.js";
import type { Column, Columns } from "./columns.js";
import type { View } from "./data-model.js";
import { linksOf, nameByKey } from "./links.js";
import { holdsDays, isOnlyRow, PLACE, tellingColumns } from "./row-grain.js";
import { type Named, PLACE_WITHIN, SEARCH_TERM, stemOf, type Things } from "./things.js";
import type { ViewSql } from "./view-sql.js";
import { ownList } from "./words.js";

/** A column that names a thing. */
export interface Link {
  thing: string;
  /** Which of the row's things it is: the item itself, or `item:replacement`. */
  role: string;
  /** The words the thing goes by, when the column has a list of its own. */
  words?: string[];
}

export type Every = "day" | "week" | "month";

export interface Day {
  column: string;
  every: Every;
}

/**
 * A column that names no thing but the kind of a row: `daily`, `weekly` and
 * `by_store` in one table each tell of all there is, in another way, and so do
 * `last_30` and `prior_30`.
 */
export interface Kinds {
  column: string;
  words: string[];
  /** How often a row of each kind comes. */
  every: Every[];
  /** The days the rows of each kind cover, counted back from today: `[29, 0]` is the last 30. */
  covers?: Array<[from: number, to: number]>;
}

export interface RowShape {
  /** What a row is about: each combination of these things is one row. */
  about: Link[];
  /** There is a row for each of these days, too. */
  day?: Day;
  /** The rows are of several kinds. */
  kinds?: Kinds;
  /** Column → the thing it names. */
  links: Map<string, Link>;
  /** The thing a row itself is, when it has a key beside what it is about: an order line. */
  rowThing?: Link;
  /** Column → the columns whose values it joins: a key such as `item|supplier`. */
  joined: Map<string, string[]>;
}

export interface Described {
  name: string;
  columns: Columns;
  view?: View;
  named: Named[];
  /** What the view's own SQL says. */
  sql?: ViewSql;
}

/** What the whole model knows, for reading one table of it. */
export interface Known {
  things: Things;
  /** The model's own names, which its descriptions quote. */
  names: ReadonlySet<string>;
}

function everyOf({ name, says, kind }: Column): Every {
  const words = `${name} ${says}`.toLowerCase();
  if (kind === "month" || /month/.test(name)) return "month";
  if (/first (day )?of (the|each) month|month start/.test(words)) return "month";
  if (/\bweeks?\b|week_|_week/.test(words)) return "week";
  return "day";
}

const MOST_PLACES = 3;

/** The thing a telling column names, made up when the model names none. */
function thingBehind(column: Column, table: Described, known: Known): Link {
  const own = table.named.find(({ primary }) => primary);
  if (own?.columns.length === 1 && own.columns[0] === column.name) {
    return { thing: own.thing, role: own.thing };
  }
  const words = ownList(column, known.names);
  const role = stemOf(column.name);
  if (column.kind === "number" && PLACE.test(column.name)) {
    known.things.add(PLACE_WITHIN, MOST_PLACES);
    return { thing: PLACE_WITHIN, role };
  }
  const thing = words ? `${role} of ${words.join(", ")}` : role;
  if (words) known.things.addWords(thing, words.length, role);
  else known.things.add(thing);
  return { thing, role, words };
}

/** Rows that are no more than rows, when nothing says what they are: that many. */
const PLAIN_ROWS = 160;

/** The rows themselves are what the table is about. */
function rowsAlone(table: Described, { things }: Known): Link {
  const thing = `row of ${table.name}`;
  things.add(thing, PLAIN_ROWS);
  return { thing, role: thing };
}

/** The things in the order they are chosen in: the many before the few, and searches after the goods that they find. */
export function inOrder(links: Iterable<Link>, things: Things): Link[] {
  const all = [...links];
  const areFound = all.some(({ thing }) => things.kind(thing) === "thing");
  const many = ({ thing }: Link): number =>
    areFound && thing === SEARCH_TERM ? 0 : things.count(thing);
  return all.sort((a, b) => many(b) - many(a) || (a.role < b.role ? -1 : 1));
}

/** What a row is about, once for each thing. */
function aboutWhat(columns: Column[], shape: RowShape, table: Described, known: Known): Link[] {
  const about = new Map<string, Link>();
  for (const column of columns) {
    let link = shape.links.get(column.name) ?? thingBehind(column, table, known);
    // One row per kit and part: both are items, and not the same one.
    if (about.has(link.role) && column.kind === "text" && /id|number|key/.test(column.name)) {
      link = { ...link, role: `${link.thing}:${stemOf(column.name)}` };
    }
    shape.links.set(column.name, link);
    if (!about.has(link.role)) about.set(link.role, link);
  }
  return inOrder(about.values(), known.things);
}

/** `last_30` is the last 30 days, and `prior_30` the 30 days before them. */
function coverOf(word: string): [number, number] {
  const days = Number(word.match(/\d{1,3}/)?.[0] ?? USUAL_SPAN);
  return /prior|prev|before/i.test(word) ? [2 * days - 1, days] : [days - 1, 0];
}

/** `daily` rows come every day and `weekly` ones every week. */
const comesEach = (word: string): Every | undefined =>
  /dai?ly|(^|_)day/.test(word) ? "day" : /week/.test(word) ? "week" : undefined;

/**
 * The kinds of rows a table keeps side by side: the stretches of time it names,
 * or what its column `kind` says when no data model does. Where some come every
 * day or every week, and the table has a column for the month as well, the
 * others have one row for each month.
 */
function kindsIn(
  telling: Column[],
  { columns, view }: Described,
  { names }: Known
): Kinds | undefined {
  const time = telling.find(({ name }) => /(^|_)(period|window)$/.test(name));
  const covered = time && ownList(time, names);
  if (time && covered?.some((word) => /\d/.test(word))) {
    const every = covered.map(() => "day" as const);
    return { column: time.name, words: covered, every, covers: covered.map(coverOf) };
  }
  const kind = columns.get("kind");
  const words = kind && !view ? ownList(kind, names) : undefined;
  if (!words) return undefined;
  const said = words.map(comesEach);
  const others = columns.has("month") && said.some(Boolean) ? "month" : "day";
  return { column: "kind", words, every: said.map((one) => one ?? others) };
}

/** A key beside what a row is about: joined from it, or the name of the row itself. */
function addKey(shape: RowShape, key: string, joins: string[] | undefined, table: Described): void {
  shape.links.delete(key);
  if (joins) shape.joined.set(key, joins);
  else {
    const thing = table.named.find(({ primary }) => primary)?.thing ?? key;
    shape.rowThing = { thing, role: thing };
  }
}

/** What a row of a table is, told from the columns that tell its rows apart. */
function shapeOfRows(table: Described, known: Known): RowShape {
  const links = linksOf(table, known);
  const shape: RowShape = { about: [], links, joined: new Map() };
  const { columns: names, key, joins } = tellingColumns(table, links, known);
  if (key) addKey(shape, key, joins, table);
  const telling = names.flatMap((name) => table.columns.get(name) ?? []);
  const day = telling.find(holdsDays);
  if (day) shape.day = { column: day.name, every: everyOf(day) };
  shape.kinds = kindsIn(telling, table, known);
  const others = telling.filter(
    (column) =>
      !holdsDays(column) && !/currency/.test(column.name) && column.name !== shape.kinds?.column
  );
  shape.about = aboutWhat(others, shape, table, known);
  if (!shape.about.length && !shape.day) shape.about = [rowsAlone(table, known)];
  if (key && shape.rowThing) links.set(key, shape.rowThing);
  nameByKey(table, shape, known);
  return shape;
}

/** The rows a view names in its own SQL are there, each once. */
function listed({ name, named, sql }: Described, { things }: Known): RowShape | undefined {
  const key = named.find(({ primary }) => primary)?.columns ?? [];
  const words = key.length === 1 ? sql?.words.get(key[0] as string) : undefined;
  if (!sql || !words) return undefined;
  const thing = `row of ${name}`;
  things.addWords(thing, words.length, "row");
  // What has a word for each row names the row as well.
  const links = [...sql.words]
    .filter(([, its]) => its.length === words.length)
    .map(([column, its]): [string, Link] => [column, { thing, role: thing, words: its }]);
  return { about: [{ thing, role: thing, words }], links: new Map(links), joined: new Map() };
}

export function rowShape(table: Described, known: Known): RowShape {
  if (isOnlyRow(table.view?.description ?? "")) {
    return { about: [], links: new Map(), joined: new Map() };
  }
  return listed(table, known) ?? shapeOfRows(table, known);
}
