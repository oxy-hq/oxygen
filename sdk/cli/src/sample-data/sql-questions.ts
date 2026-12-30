/**
 * SQL that a page or a function sends itself, answered from the made-up
 * tables: the ones the data model reads, and others made for what the text
 * says is in them.
 */

import { messageOf, type Rows } from "../local-app/answers.js";
import { AddedRows } from "./added-rows.js";
import { catalogueFor, isCatalogue } from "./catalogue.js";
import { fromClickHouse } from "./clickhouse-words.js";
import type { UsesByColumn } from "./column-uses.js";
import type { Column } from "./columns.js";
import type { DataModel } from "./data-model.js";
import type { Database } from "./database.js";
import type { Declared } from "./sql-columns.js";
import { extraFor, type Needs, needsOf } from "./sql-needs.js";
import { usesIn, withTables } from "./sql-reads.js";
import { SqlTables } from "./sql-tables.js";
import { SqlTexts, type Understood } from "./sql-texts.js";
import type { Table } from "./table-list.js";
import type { Tables } from "./tables.js";
import type { Things } from "./things.js";
import type { SqlQuestion } from "./world.js";

/** The most rows the platform sends for one SQL text. */
const MOST_ROWS = 10_000;

/** What the data model says about a column of each name, wherever it says it first. */
export function declaredIn(tables: Tables): Declared {
  const known = new Map<string, Column>();
  for (const { columns } of tables.all()) {
    for (const column of columns.values()) {
      if (column.declared && !known.has(column.name)) known.set(column.name, column);
    }
  }
  return (name) => known.get(name);
}

/** Where a filler stood for the name of a table, or of a column, nothing is known. */
const isFiller = (name: string): boolean => /^(x|null)(\.|$)/i.test(name);

export class SqlQuestions {
  private readonly texts: SqlTexts;
  /** The app's own views, by their names. */
  private readonly views = new Map<string, Understood>();
  /** What the app's functions have added to the tables. */
  readonly added: AddedRows;

  constructor(
    model: DataModel,
    private readonly tables: Tables,
    private readonly things: Things,
    private readonly database: Database,
    private readonly declared: Declared
  ) {
    this.texts = new SqlTexts(model, database);
    this.added = new AddedRows(database);
  }

  /**
   * Takes in the SQL the app's own files hold, and the words they list for a
   * column, before any question is asked.
   */
  async learn(texts: string[][], listed: ReadonlyMap<string, string[]>): Promise<void> {
    const found = new SqlTables(this.things, this.declared);
    for (const ways of texts) {
      const all = ways.flatMap((way) => [way, fromClickHouse(way)]);
      const understood = await this.texts.firstUnderstood(all);
      if (understood) found.add(understood.reads);
    }
    found.teach();
    for (const table of found.described(listed)) {
      for (const name of table.columns.keys()) if (isFiller(name)) table.columns.delete(name);
      if (!isFiller(table.name) && table.columns.size) this.tables.add(table);
    }
  }

  /** Takes in the SQL of the app's own views, by their names. */
  async learnViews(views: ReadonlyMap<string, string>): Promise<void> {
    for (const [name, sql] of views) {
      const understood = await this.texts.firstUnderstood([sql]);
      if (understood) this.views.set(name.toLowerCase(), understood);
    }
  }

  /** The table for `name`, made from this text alone when no file and no data model told of it. */
  private tableFor(name: string, columns: Set<string>, uses: UsesByColumn): Table {
    const known = this.tables.find(name);
    if (known) return known;
    const said = `${name} (${[...columns].sort().join()})`;
    const made = this.tables.find(said);
    if (made) return made;
    const alone = new SqlTables(this.things, this.declared);
    alone.addTable(name, columns, uses);
    const [table] = alone.described();
    return this.tables.add({ columns: new Map(), named: [], ...table, name: said });
  }

  /**
   * A view of the app's own that picks out rows of one table, such as the last
   * one saved for each day: its made-up rows go through its SQL, together with
   * the rows added to that table. Undefined when that leaves none.
   */
  private async throughView(name: string, needed: Set<string>, uses: UsesByColumn) {
    const view = this.views.get(name.toLowerCase());
    if (!view) return undefined;
    const [[below, columns] = ["", []], ...others] = needsOf(view.reads, this.tables);
    if (!below || others.length) return undefined;
    const all = new Map([...usesIn(view.reads, below), ...uses]);
    const filled = await this.idOf(name, new Set([...needed, ...columns]), all, below);
    const sql = withTables(view.sql, view.reads.places, () => `made_up.${filled}`);
    const seen = `made_up.${filled}_seen`;
    await this.database.run(`CREATE OR REPLACE VIEW ${seen} AS ${sql}`);
    const { rows } = await this.database.read(`SELECT 1 FROM ${seen} LIMIT 1`);
    return rows.length ? `${filled}_seen` : undefined;
  }

  /** What the database calls the table `name` that `sql` reads. */
  private async tableIn(sql: string, name: string, needed: Set<string>, uses: UsesByColumn) {
    const seen = isCatalogue(name)
      ? await catalogueFor(sql, needed, uses, this.database)
      : await this.throughView(name, needed, uses).catch(() => undefined);
    return seen ?? this.idOf(name, needed, uses);
  }

  /** What the database calls the table `name`, with what a text needs of it and the rows added `to` it. */
  private async idOf(name: string, needed: Set<string>, uses: UsesByColumn, to = name) {
    const table = this.tableFor(name, needed, uses);
    const id = await this.tables.ready(table, extraFor(table, needed, uses, this.declared));
    return this.added.with(id, to);
  }

  private async run(understood: Understood, needs: Needs, isClickHouse: boolean): Promise<Rows> {
    const { sql, reads } = understood;
    const ids = new Map<string, string>();
    for (const [name, needed] of needs)
      ids.set(name, await this.tableIn(sql, name, needed, usesIn(reads, name)));
    const text = withTables(sql, reads.places, (table) => `made_up.${ids.get(table)}`);
    // A sum has 64 bits there, and those the platform sends as a number.
    const { columns, rows } = await this.database.read(text, [], isClickHouse);
    return { columns, rows: rows.slice(0, MOST_ROWS), truncated: rows.length >= MOST_ROWS };
  }

  async answer(question: SqlQuestion): Promise<Rows> {
    const isClickHouse = this.texts.isClickHouse(question);
    try {
      const understood = await this.texts.read(question);
      return await this.run(understood, needsOf(understood.reads, this.tables), isClickHouse);
    } catch (error) {
      if (!isClickHouse) throw error;
      // What this machine's database says of SQL that is meant for another one proves nothing.
      throw new Error(`this SQL cannot be run here: ${messageOf(error)}`);
    }
  }
}
