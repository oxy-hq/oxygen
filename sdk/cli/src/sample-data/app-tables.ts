/**
 * A table the app made for itself, read as if the data model described it: its
 * items and stores are those of the data model, and its columns hold what the
 * data model says about columns of the same name.
 */

import { type Column, type Columns, newColumn } from "./columns.js";
import type { Everywhere } from "./making.js";
import { type Described, type RowShape, rowShape } from "./row-shape.js";
import type { Declared } from "./sql-columns.js";
import { type Named, singular, stemOf, type Things } from "./things.js";
import { ANY_TABLE } from "./words.js";
import type { TableColumn, TableShape } from "./world.js";

/** `read`: the column as the app's own SQL speaks of it, with the words it looks for there. */
function columnFor(
  { name, type, oneOf, nullable }: TableColumn,
  declared: Declared,
  read: Column | undefined
): Column {
  const kind = type === "string" ? "text" : type === "integer" ? "number" : type;
  const known = declared(name);
  const column = { ...newColumn(name, kind), required: !nullable };
  // Words lent by another table's column of that name lack one that the app looks for in this one.
  const isIts = [...(read?.words ?? [])].every((word) => oneOf?.includes(word));
  if (oneOf?.length && isIts) return { ...column, words: new Set(oneOf), closed: true };
  if (read?.words.size) return { ...column, words: read.words };
  if (known?.kind !== kind || ANY_TABLE.test(name)) return column;
  const { says, samples, words } = known;
  return { ...column, says, samples: [...samples], words: new Set(words) };
}

/** The thing the rows of one of the app's own tables are. */
const thingOfTable = (table: string): string => `own ${singular(table)}`;

/** The thing `column` names: a row of another of the app's tables, or one of the data model's. */
function thingFor(
  column: string,
  { references, name }: TableShape,
  { things }: Everywhere
): string | undefined {
  const to = references.find((one) => one.column === column && one.table !== name)?.table;
  return to ? thingOfTable(to) : things.named(column);
}

/** `location_id` names a place, whether the data model speaks of one or not. */
function learnIds({ columns }: TableShape, things: Things): void {
  for (const { name, type } of columns) {
    if (type !== "string" || !/_id$/.test(name) || things.named(name)) continue;
    things.add(stemOf(name));
    things.names(name, stemOf(name));
  }
}

/** The things a table names, its own key first. */
function namedIn(table: TableShape, columns: Columns, everywhere: Everywhere): Named[] {
  const named: Named[] = [];
  const key = table.primaryKey.filter((name) => columns.has(name));
  const [only, ...others] = key;
  // A table with one row for each day is about the days, not about things of its own.
  const ofDays = !others.length && /^date/.test(columns.get(only ?? "")?.kind ?? "");
  if (only !== undefined && !ofDays) {
    const own = others.length
      ? table.name
      : (thingFor(only, table, everywhere) ?? thingOfTable(table.name));
    named.push({ thing: own, primary: true, columns: key });
  }
  for (const { column } of table.references) {
    const thing = thingFor(column, table, everywhere);
    if (!thing || key.join() === column) continue;
    named.push({ thing, primary: false, columns: [column] });
  }
  return named;
}

/** The columns that hold what a row of the table is called. */
const ITS_NAME = ["name", "label", "title"];

/** `label` of a table of forms is what the form of the row is called. */
function nameRows({ columns, named }: Described, shape: RowShape): void {
  const own = named.find(({ primary, columns: keys }) => primary && keys.length === 1);
  const link = own && shape.links.get(own.columns[0] as string);
  if (!link) return;
  for (const name of ITS_NAME) {
    const column = columns.get(name);
    if (column?.kind === "text" && !column.words.size) shape.links.set(name, link);
  }
}

/** Each line of a bill is about something of its own, whatever its key is made of. */
export function aboutLines(
  shape: RowShape,
  table: TableShape,
  { things }: Everywhere,
  count: number
) {
  const thing = `line of ${table.name}`;
  things.addWords(thing, count, "line");
  return { ...shape, about: [{ thing, role: thing }], rowThing: undefined, kinds: undefined };
}

/** The table as the data model would have it, with up to `count` things of its own. */
export function readAppTable(
  table: TableShape,
  count: number,
  everywhere: Everywhere,
  declared: Declared,
  read: Columns | undefined
): { described: Described; shape: RowShape } {
  const columns: Columns = new Map(
    table.columns.map((column) => [
      column.name,
      columnFor(column, declared, read?.get(column.name))
    ])
  );
  learnIds(table, everywhere.things);
  const named = namedIn(table, columns, everywhere);
  for (const { thing } of named) everywhere.things.add(thing, count);
  const described = { name: table.name, columns, named };
  const shape = rowShape(described, everywhere);
  nameRows(described, shape);
  return { described, shape };
}
