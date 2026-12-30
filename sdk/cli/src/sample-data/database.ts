/**
 * The database the made-up rows live in: DuckDB in memory, which runs the SQL
 * the data model compiles to and reads SQL texts for the rest of this folder.
 */

import type { DuckDBConnection, DuckDBType, DuckDBValue } from "@duckdb/node-api";
import type { Rows } from "../local-app/answers.js";
import { DUCKDB, loadTool } from "../local-app/tools.js";
import type { SqlNode } from "./sql-tree.js";

type DuckDb = typeof import("@duckdb/node-api");

/** How the database keeps a column. A day is a number of days since 1970, a moment of milliseconds. */
export type Kept = "text" | "number" | "whole" | "boolean" | "date" | "datetime" | "numbers";

export interface FilledColumn {
  name: string;
  kept: Kept;
  values: unknown[];
}

export interface Parsed {
  /** The tree of each statement of the text; `undefined` when it cannot be read. */
  statements?: SqlNode[];
  error?: string;
}

export interface Database {
  run(sql: string): Promise<void>;
  /** The rows as the platform sends them: a wide sum and a decimal as text, unless `plain`. */
  read(sql: string, params?: string[], plain?: boolean): Promise<Rows>;
  parse(sql: string): Promise<Parsed>;
  /** Makes the table anew and fills it. */
  fill(table: string, columns: FilledColumn[], count: number): Promise<void>;
  /** Ends what is running, and answers none of what waits. */
  close(): Promise<void>;
}

export const quoted = (name: string): string => `"${name.replaceAll('"', '""')}"`;

/** What comes out of the database as text, a fraction only when it is `NaN`, and is sent as a number. */
const NUMBER = /^(U?BIGINT|DOUBLE|FLOAT)$/;
const PLAIN_NUMBER = /^(U?(BIG|HUGE)INT$|DOUBLE$|FLOAT$|DECIMAL)/;
/** The platform hands on `NaN` and `Infinity` as `null`, to a page and to a function. */
const finite = (value: number): number | null => (Number.isFinite(value) ? value : null);

interface Keeping {
  type: DuckDBType;
  /** What the database wants for one value. */
  write(value: unknown): DuckDBValue;
}

/** How the database keeps each sort of column. */
function keepings(duckdb: DuckDb): Record<Kept, Keeping> {
  const { VARCHAR, DOUBLE, BIGINT, BOOLEAN, DATE, TIMESTAMP, LIST } = duckdb;
  const write = (value: unknown): DuckDBValue => value as DuckDBValue;
  const whole = (value: unknown): bigint => BigInt(value as number);
  return {
    text: { type: VARCHAR, write },
    number: { type: DOUBLE, write },
    boolean: { type: BOOLEAN, write },
    whole: { type: BIGINT, write: whole },
    date: { type: DATE, write: (day) => new duckdb.DuckDBDateValue(day as number) },
    datetime: {
      type: TIMESTAMP,
      write: (at) => new duckdb.DuckDBTimestampValue(whole(at) * 1000n)
    },
    numbers: { type: LIST(BIGINT), write: (all) => duckdb.listValue((all as number[]).map(whole)) }
  };
}

/** One batch of an append holds at most this many rows. */
const BATCH = 2048;

async function append(
  duckdb: DuckDb,
  connection: DuckDBConnection,
  table: string,
  columns: FilledColumn[],
  count: number
): Promise<void> {
  const kept = keepings(duckdb);
  const appender = await connection.createAppender(table, "made_up");
  for (let from = 0; from < count; from += BATCH) {
    const chunk = duckdb.DuckDBDataChunk.create(columns.map((column) => kept[column.kept].type));
    const rows = Math.min(BATCH, count - from);
    chunk.setColumns(
      columns.map((column) =>
        column.values
          .slice(from, from + rows)
          .map((value) => (value === null ? null : kept[column.kept].write(value)))
      )
    );
    appender.appendDataChunk(chunk);
  }
  appender.closeSync();
}

/** The functions behind every word SQL has for this moment, by the kind of value they give. */
const CLOCK = {
  TIMESTAMPTZ: ["now", "get_current_timestamp", "transaction_timestamp"],
  TIMESTAMP: ["current_localtimestamp"],
  DATE: ["today", "current_date"]
};

/** Puts the made-up moment in the place of this machine's clock. */
async function setClock(connection: DuckDBConnection, now: number): Promise<void> {
  const moment = `TIMESTAMPTZ '${new Date(now).toISOString()}'`;
  for (const [type, names] of Object.entries(CLOCK)) {
    for (const name of names) {
      await connection.run(`CREATE MACRO ${name}() AS CAST(${moment} AS ${type})`);
    }
  }
}

/**
 * One piece of work after the other. A page asks for many things at once, and
 * a second statement on the same connection would end the first.
 */
function oneByOne(): <T>(work: () => Promise<T>) => Promise<T> {
  let last: Promise<unknown> = Promise.resolve();
  return (work) => {
    const mine = last.then(work);
    last = mine.catch(() => undefined);
    return mine;
  };
}

/** `now` is the moment every text that asks for the time is told. */
export async function openDatabase(now: number): Promise<Database> {
  const duckdb = await loadTool<DuckDb>(DUCKDB);
  const instance = await duckdb.DuckDBInstance.create(":memory:");
  const connection = await instance.connect();
  // One thread, so that rows nobody asked to sort come in the same order every time.
  await connection.run("SET threads = 1");
  await connection.run("SET TimeZone = 'UTC'");
  // The platform writes a moment in UTC and names no zone; the library would take this machine's.
  Object.assign(duckdb.DuckDBTimestampTZValue, { timezoneOffsetInMinutes: undefined });
  await setClock(connection, now);
  // A page writes its own SQL, and SQL can name a file or an address. From here on neither opens.
  await connection.run("SET enable_external_access = false");
  await connection.run("CREATE SCHEMA made_up");
  const turn = oneByOne();
  /** There once it is being closed: it ends what runs. */
  let stopping: NodeJS.Timeout | undefined;
  const inTurn: typeof turn = (work) =>
    turn(() => (stopping ? Promise.reject(new Error("the made-up data is closed")) : work()));
  const read: Database["read"] = async (sql, params = [], plain = false) => {
    const got = await inTurn(() => connection.runAndReadAll(sql, params));
    const wanted = plain ? PLAIN_NUMBER : NUMBER;
    const numeric = got.columnTypes().map((type) => wanted.test(String(type)));
    const rows = got.getRowsJson() as unknown[][];
    return {
      columns: got.columnNames(),
      rows: rows.map((row) =>
        row.map((value, at) =>
          numeric[at] && typeof value === "string" ? finite(Number(value)) : value
        )
      )
    };
  };
  const parse = async (sql: string): Promise<Parsed> => {
    const { rows } = await read("SELECT json_serialize_sql(?::VARCHAR)", [sql]);
    const tree = JSON.parse(String(rows[0]?.[0])) as {
      error: boolean;
      error_message?: string;
      statements?: SqlNode[];
    };
    return tree.error ? { error: tree.error_message } : { statements: tree.statements };
  };
  return {
    read,
    run: async (sql) => {
      await inTurn(() => connection.run(sql));
    },
    parse,
    fill: async (table, columns, count) => {
      const types = keepings(duckdb);
      const shape = columns.map(({ name, kept }) => `${quoted(name)} ${String(types[kept].type)}`);
      await inTurn(async () => {
        await connection.run(
          `CREATE OR REPLACE TABLE made_up.${quoted(table)} (${shape.join(", ")})`
        );
        await append(duckdb, connection, table, columns, count);
      });
    },
    close: () => {
      // Closed in the middle of a statement, a connection waits for it for ever, and this process with
      // it. A statement that has not quite begun does not hear it the first time.
      stopping = setInterval(() => connection.interrupt(), 20);
      return turn(async () => {
        clearInterval(stopping);
        connection.closeSync();
        instance.closeSync();
      });
    }
  };
}
