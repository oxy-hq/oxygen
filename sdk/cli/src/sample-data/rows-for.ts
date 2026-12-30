/**
 * Rows for a table the app made for itself. A column that points at another
 * table of the app holds a key that is there.
 */

import { amountOf } from "./amounts.js";
import { aboutLines, readAppTable } from "./app-tables.js";
import { billsOf, type Line, linesFor, type Row } from "./bill-lines.js";
import { ownBook } from "./books.js";
import type { Column, Columns } from "./columns.js";
import type { Kept } from "./database.js";
import { asText } from "./json-texts.js";
import { filled } from "./makers.js";
import type { Everywhere, Making } from "./making.js";
import { PLACE } from "./row-grain.js";
import { combinations, rowKeys } from "./row-keys.js";
import type { Declared } from "./sql-columns.js";
import type { ColumnType, TableColumn, TableShape } from "./world.js";

/** How a kept value reads in a row that goes into another database. */
const WRITTEN: Partial<Record<Kept, (value: unknown) => unknown>> = {
  date: (value) => new Date((value as number) * 86_400_000).toISOString().slice(0, 10),
  datetime: (value) => new Date(value as number).toISOString()
};

/** How many of the latest days a table with a row for each day has. */
const DAYS = 5;

/** Makes values that must differ from each other so. */
function distinct(values: unknown[]): unknown[] {
  const seen = new Set<unknown>();
  return values.map((value, at) => {
    let one = value;
    for (let more = 2; one !== null && seen.has(one); more++) {
      one =
        typeof value === "number"
          ? value + (at + 1) * 1000 * (more - 1)
          : `${asText(value)} ${more}`;
    }
    seen.add(one);
    return one;
  });
}

function valuesOf(column: Column, { type, unique }: TableColumn, making: Making): unknown[] {
  const { kept, values } = filled(column, making);
  if (unique && type === "string") {
    // The app may ask for a key by its word, such as the one row of its settings: those are there.
    const asked = [...column.words];
    return values.map((value, row) => asked[row] ?? value);
  }
  const written =
    type === "integer" ? (value: unknown) => Math.round(value as number) : WRITTEN[kept];
  return written ? values.map((value) => (value === null ? null : written(value))) : values;
}

/** What the bill decides on each of its lines: the key of the bill, the place, the cost. */
function toldByBills(table: TableShape, { table: { columns } }: Making, lines: Line[]) {
  const told = new Map<string, unknown[]>();
  const bills = billsOf(table);
  for (const { column, table: to, toColumn } of table.references) {
    if (to === bills)
      told.set(
        column,
        lines.map(({ bill }) => bill[toColumn])
      );
  }
  const place = table.columns.find(({ name }) => PLACE.test(name));
  if (place)
    told.set(
      place.name,
      lines.map((line) => line.place)
    );
  const money = [...columns.values()].filter(
    (column) => amountOf(column, { name: table.name, columns })?.unit === "money"
  );
  const [cost, ...others] = money;
  if (cost && !others.length) {
    const inCents = cost.name.endsWith("_cents");
    told.set(
      cost.name,
      lines.map(({ cents }) => (inCents ? cents : cents / 100))
    );
  }
  return told;
}

/** What another table's column of the same name holds, in the type of this one. */
const HELD: Record<ColumnType, (value: unknown) => unknown> = {
  string: asText,
  integer: (value) => Math.round(Number(value)),
  number: Number,
  boolean: Boolean,
  date: asText,
  datetime: asText
};

/** What `row`, of a table that has some columns of the same name, gives for `columns`. */
function heldBy(row: Row, { columns }: TableShape): Row {
  const fits = columns.filter(({ name, nullable, oneOf }) => {
    const value = row[name];
    if (value === null) return nullable;
    return value !== undefined && (oneOf?.includes(asText(value)) ?? true);
  });
  return Object.fromEntries(
    fits.map(({ name, type }) => [name, row[name] === null ? null : HELD[type](row[name])])
  );
}

/** Gives a line whose number another line of the same bill has the next one: the table's key forbids it. */
function numbered(rows: Row[], { columns, primaryKey }: TableShape): Row[] {
  const line = columns.find(({ name, type }) => type === "integer" && primaryKey.includes(name));
  if (!line || primaryKey.length < 2) return rows;
  const taken = new Set<string>();
  return rows.map((row) => {
    const one = { ...row };
    const key = (): string => primaryKey.map((name) => asText(one[name])).join("\n");
    const first = Number(row[line.name]) || 0;
    for (let more = 1; taken.has(key()); more++) one[line.name] = first + more;
    taken.add(key());
    return one;
  });
}

export class OwnRows {
  /** The rows made for each table, for those that point at them. */
  private readonly made = new Map<string, Row[]>();

  constructor(
    private readonly everywhere: Everywhere,
    private readonly declared: Declared,
    /** The columns of a table as the app's own SQL speaks of them. */
    private readonly readIn: (table: string) => Columns | undefined
  ) {}

  /** Keys of the other tables, as the rows made for them have them. */
  private pointed({ references }: TableShape, { shape, keys }: Making): Map<string, unknown[]> {
    const values = new Map<string, unknown[]>();
    for (const { column, table, toColumn } of references) {
      const numbers = keys.things.get(shape.links.get(column)?.role ?? "");
      const rows = this.made.get(table) ?? [];
      if (!numbers || !rows.length) continue;
      const keysThere = rows.map((row) => row[toColumn]);
      values.set(
        column,
        Array.from(numbers, (number) => keysThere[(number - 1) % rows.length])
      );
    }
    return values;
  }

  /** What the values of the table are made from: it shares its amounts with no other. */
  private makingOf(table: TableShape, count: number, areLines: boolean): Making {
    const { everywhere } = this;
    const { things, calendar } = everywhere;
    const read = this.readIn(table.name);
    const { described, shape: own } = readAppTable(table, count, everywhere, this.declared, read);
    const shape = areLines ? aboutLines(own, table, everywhere, count) : own;
    const about = combinations(shape.about, count, things);
    const book = ownBook(described, shape.about, about, everywhere);
    return {
      table: described,
      shape,
      keys: rowKeys(shape, about, things, calendar, DAYS),
      everywhere,
      book: () => book
    };
  }

  /**
   * Up to `count` rows for `table`, or a few for each bill where it holds the
   * lines of bills. Tables it points at come before it. A table has a row for
   * each of `start`, where there are such rows, and what they hold.
   */
  rowsFor(table: TableShape, count: number, start: Row[] = []): Row[] {
    const made = this.make(table, Math.max(count, start.length));
    const both = start.map((row, at) => ({ ...made[at % made.length], ...heldBy(row, table) }));
    const rows = start.length ? numbered(both, table) : made;
    this.made.set(table.name, rows);
    return rows;
  }

  private make(table: TableShape, count: number): Row[] {
    const bills = this.made.get(billsOf(table) ?? "");
    const lines = bills?.length ? linesFor(table.name, bills) : undefined;
    const most = lines?.length ?? count;
    const making = this.makingOf(table, most, lines !== undefined);
    const told = new Map([
      ...this.pointed(table, making),
      ...(lines ? toldByBills(table, making, lines) : [])
    ]);
    const values = table.columns.map((shape) => {
      const column = making.table.columns.get(shape.name) as Column;
      const made = told.get(shape.name) ?? valuesOf(column, shape, { ...making, told });
      return shape.unique ? distinct(made) : made;
    });
    return Array.from({ length: Math.min(most, making.keys.count) }, (_, row) =>
      Object.fromEntries(table.columns.map(({ name }, at) => [name, values[at]?.[row]]))
    );
  }
}
