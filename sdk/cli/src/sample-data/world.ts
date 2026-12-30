/**
 * The made-up world behind one app: one set of rows, asked in three ways.
 *
 * A page asks the data model or sends SQL, and the app's own functions ask
 * both. The app's own tables, the ones its migrations make, are filled out of
 * the same world, so an item saved in one of them is an item of the data model
 * too.
 */

import type { Rows } from "../local-app/answers.js";
import type { RowsNow } from "./copies.js";

export interface SqlQuestion {
  sql: string;
  /** The `{{ name }}` values of the text. */
  params?: Record<string, unknown>;
  /** The database it names; the workspace's own when absent. */
  database?: string;
}

export type ColumnType = "string" | "integer" | "number" | "boolean" | "date" | "datetime";

export interface TableColumn {
  name: string;
  type: ColumnType;
  nullable: boolean;
  /** The words a rule of the table allows. */
  oneOf?: string[];
  /** No two rows share a value. */
  unique?: boolean;
}

/** A table no data model names, such as one an app's own migration makes. */
export interface TableShape {
  name: string;
  columns: TableColumn[];
  primaryKey: string[];
  /** Columns that hold the key of another table of the app. */
  references: Array<{ column: string; table: string; toColumn: string }>;
}

export interface World {
  /** Answers a question to the data model, in the shape the SDK sends it. */
  semantic(question: unknown): Promise<Rows>;
  sql(question: SqlQuestion): Promise<Rows>;
  /** Puts rows into the table that SQL calls `table`: the next question reads them, too. */
  add(table: string, rows: Array<Record<string, unknown>>): void;
  /**
   * Up to `count` made-up rows for `table`, by column name; of a table that
   * holds the lines of another one, a few for each row made for that one; of
   * one that the data model has a copy of, as many as the copy has.
   */
  rowsFor(table: TableShape, count: number): Promise<Array<Record<string, unknown>>>;
  /** From now on the data model's copies of the app's own tables have these rows. It reads them only when there is one. */
  copy(read: () => Promise<RowsNow[]>): Promise<void>;
  /** Write down something that could not be made up, or only on a guess. */
  note(gap: string): void;
  close(): Promise<void>;
}
