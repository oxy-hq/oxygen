/**
 * The platform's copy of the tables an app has for itself, which the data
 * model reads: `oltp_shop.budgets` holds the rows of the table `budgets` of
 * the app `shop`.
 *
 * It has the app's own rows, so what a function saved is in the next answer.
 * The rows are taken when a run of a function is over, and never while a
 * question waits for them: a function may ask it with a transaction open, and
 * the app's tables have one connection.
 */

import type { DataModel } from "./data-model.js";
import { type Database, quoted } from "./database.js";
import type { Store } from "./own-tables-store.js";
import type { Table, TableList } from "./table-list.js";

/** The rows of one of the app's own tables, each value as text. */
export interface RowsNow {
  table: string;
  /** Each with its type, as Postgres writes it. */
  columns: Array<{ name: string; type: string }>;
  rows: Array<Array<string | null>>;
}

const COLUMNS = `
  SELECT c.relname AS "table", a.attname AS name, format_type(a.atttypid, a.atttypmod) AS type,
    COALESCE(a.attnum = ANY(k.indkey::int2[]), false) AS "isKey"
  FROM pg_class c
  JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped
  LEFT JOIN pg_index k ON k.indrelid = c.oid AND k.indisprimary
  WHERE c.relnamespace = current_schema()::regnamespace AND c.relkind = 'r'
  ORDER BY c.relname, a.attnum`;

const isList = (type: string): boolean => type.endsWith("[]");

/** Every one of the app's own tables as it is now. A row that was changed keeps its place. */
export async function rowsNow(store: Store): Promise<RowsNow[]> {
  const leave = await store.turn();
  try {
    const { rows: all } = await store.pg.query<{
      table: string;
      name: string;
      type: string;
      isKey: boolean;
    }>(COLUMNS);
    const read: RowsNow[] = [];
    for (const table of new Set(all.map((column) => column.table))) {
      const columns = all.filter((column) => column.table === table);
      const values = columns.map(({ name, type }) =>
        isList(type) ? `to_json(${quoted(name)})::text` : `${quoted(name)}::text`
      );
      const key = columns.filter(({ isKey }) => isKey).map(({ name }) => quoted(name));
      const { rows } = await store.pg.query<Array<string | null>>(
        `SELECT ${values.join()} FROM ${quoted(table)} ${key.length ? `ORDER BY ${key.join()}` : ""}`,
        [],
        { rowMode: "array" }
      );
      read.push({ table, columns: columns.map(({ name, type }) => ({ name, type })), rows });
    }
    return read;
  } finally {
    leave();
  }
}

/** The types that the copy has too. Of any other it holds the text. */
const SAME: Array<[postgres: RegExp, copy: string]> = [
  [/^(smallint|integer|bigint|boolean|uuid|date|real|double precision)$/, ""],
  [/^time(\(\d\))? without time zone$/, "TIME"],
  [/^timestamp(\(\d\))? without time zone$/, "TIMESTAMP"],
  [/^timestamp(\(\d\))? with time zone$/, "TIMESTAMPTZ"]
];
/** The most digits that the copy keeps as a number. */
const MOST_DIGITS = 38;

/** What the copy keeps a column of this type as (`oltp_changes/relay/table.rs`). */
function kindInCopy(type: string): string {
  if (isList(type)) {
    const one = kindInCopy(type.slice(0, -2));
    return one === "VARCHAR" ? one : `${one}[]`;
  }
  const [, digits, after] = /^numeric\((\d+),(\d+)\)$/.exec(type) ?? [];
  if (Number(digits) <= MOST_DIGITS && Number(after) <= Number(digits)) {
    return `DECIMAL(${digits}, ${after})`;
  }
  const same = SAME.find(([postgres]) => postgres.test(type));
  return same ? same[1] || type : "VARCHAR";
}

export class Copies {
  /** The app's own tables as they were after the last run, by what the data model calls the copy. */
  private readonly now = new Map<string, RowsNow>();
  /** What the database holds of each table by its name there. */
  private readonly there = new Map<string, { own: RowsNow; put: Promise<void> }>();

  /** `schema`: where the copies are, `oltp_shop`; undefined for an app that can have no table. */
  constructor(
    private readonly database: Database,
    readonly schema: string | undefined
  ) {}

  /** Whether anything asks for a copy: only then are the rows worth reading. */
  areRead({ views }: DataModel, tables: TableList): boolean {
    const start = `${this.schema}.`;
    return (
      this.schema !== undefined &&
      ([...views.values()].some(({ sql }) => sql?.includes(start)) ||
        tables.all().some(({ name }) => name.startsWith(start)))
    );
  }

  /**
   * The table whose made-up rows the app's own table `name` starts out with: its copy, or a view of
   * the same name that is made from it. So the app and its screens have the same keys.
   */
  startOf(name: string, tables: TableList): Table | undefined {
    const copy = `${this.schema}.${name}`;
    const found = tables.find(copy);
    if (found?.name.toLowerCase() === copy) return found;
    const view = tables.find(`view ${name}`);
    return view?.view?.sql?.match(new RegExp(`\\b${copy}(?!\\w)`)) ? view : undefined;
  }

  /** The tables are like this from now on. One that has been empty from the start stays made up. */
  take(all: RowsNow[]): void {
    for (const own of all) {
      const name = `${this.schema}.${own.table}`;
      if (own.rows.length || this.now.has(name)) this.now.set(name, own);
    }
  }

  /** Puts the app's rows in the place of the made-up ones. False when `table` is no copy. */
  async put({ id, name }: Table): Promise<boolean> {
    const own = this.now.get(name.toLowerCase());
    if (!own) return false;
    const there = this.there.get(id);
    if (there?.own !== own) {
      const before = there?.put.catch(() => undefined);
      this.there.set(id, { own, put: Promise.resolve(before).then(() => this.write(id, own)) });
    }
    await this.there.get(id)?.put;
    return true;
  }

  private async write(id: string, { columns, rows }: RowsNow): Promise<void> {
    const texts = columns.map(({ name }, at) => ({
      name,
      kept: "text" as const,
      values: rows.map((row) => row[at])
    }));
    await this.database.fill(`${id}_own`, texts, rows.length);
    const values = columns.map(
      ({ name, type }) => `CAST(${quoted(name)} AS ${kindInCopy(type)}) AS ${quoted(name)}`
    );
    await this.database.run(
      `CREATE OR REPLACE TABLE made_up.${id} AS SELECT ${values.join()} FROM made_up.${id}_own`
    );
  }
}
