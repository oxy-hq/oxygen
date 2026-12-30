/**
 * Builds the made-up world behind one app from its data model: what the model
 * names, what its tables hold, and the rows a question reads.
 */

import { writerSchema } from "@oxy-hq/sdk/testing";
import type { LocalApp } from "../local-app/app.js";
import { calendarAt } from "./calendar.js";
import { CLICKHOUSE_MACROS } from "./clickhouse-words.js";
import { Looks } from "./codes.js";
import { modelColumns } from "./columns.js";
import { Copies } from "./copies.js";
import { type DataModel, loadDataModel } from "./data-model.js";
import { openDatabase } from "./database.js";
import type { SampleOptions } from "./index.js";
import type { Everywhere } from "./making.js";
import { thingsOf } from "./model-things.js";
import { migrationsIn } from "./own-tables.js";
import { comparePeers, type PeerQuestion } from "./peers.js";
import { type Question, Questions } from "./questions.js";
import { OwnRows } from "./rows-for.js";
import { declaredIn, SqlQuestions } from "./sql-questions.js";
import { Tables } from "./tables.js";
import { viewSqls } from "./view-sql.js";
import { addWords, shareWords } from "./words.js";
import type { World } from "./world.js";
import { listedWords, viewsIn, writtenSql } from "./written-sql.js";

/** The names the model gives its own parts; its descriptions quote them as they quote words. */
function modelNames(model: DataModel): Set<string> {
  const names = new Set<string>();
  for (const view of model.views.values()) {
    names.add(view.name);
    for (const { name, expr } of [...view.dimensions, ...view.measures]) {
      names.add(name);
      if (expr) names.add(expr);
    }
  }
  return names;
}

const CURRENCY = /(?<![A-Za-z])(USD|CAD|EUR|GBP|AUD)(?![A-Za-z])/i;

/** The money the data model names: `cost_cad` names one, too. */
const currencyOf = (model: DataModel): string =>
  JSON.stringify([...model.views.values()])
    .match(CURRENCY)?.[0]
    .toUpperCase() ?? "USD";

/** The world, and what a person may want to know about it. */
export interface MadeWorld extends World {
  gaps(): string[];
  /** Each thing against the others of its sort. */
  peers(question: unknown): Promise<unknown>;
}

export async function makeWorld(app: LocalApp, options: SampleOptions): Promise<MadeWorld> {
  const database = await openDatabase(options.now);
  for (const macro of CLICKHOUSE_MACROS) await database.run(macro);
  const model = loadDataModel(app.workspace);
  const columns = await modelColumns(model, database);
  const sqls = await viewSqls(model, database);
  for (const [view, { words }] of sqls) addWords(columns.get(view)?.columns, words);
  const tablesOf = [...columns.values()].map((view) => view.columns);
  const names = modelNames(model);
  shareWords(tablesOf, names);
  const { things, named } = thingsOf(model, columns, sqls);
  const calendar = calendarAt(options.now);
  const everywhere: Everywhere = {
    things,
    names,
    looks: new Looks(tablesOf, things),
    currency: currencyOf(model),
    calendar
  };
  const copies = new Copies(database, writerSchema(app.slug)?.replace(/^app_/, "oltp_"));
  const tables = new Tables(database, everywhere, copies);
  tables.addModel(model, { columns, named, sqls });
  const declared = declaredIn(tables);
  const sql = new SqlQuestions(model, tables, things, database, declared);
  const migrations = migrationsIn(app, "airhouseMigrations").map((one) => one.sql);
  await sql.learn(writtenSql(app.dir), listedWords(migrations));
  await sql.learnViews(viewsIn(migrations));
  tables.settled();
  const questions = new Questions(model, tables, database);
  const ownRows = new OwnRows(everywhere, declared, (name) => tables.find(name)?.columns);
  const gaps = new Set<string>();
  let isClosed = false;
  return {
    semantic: (question) => questions.answer(question as Question),
    sql: (question) => sql.answer(question),
    add: (table, rows) => sql.added.add(table, rows),
    peers: (question) =>
      comparePeers(question as PeerQuestion, model, (one) => questions.answer(one)),
    rowsFor: async (table, count) => {
      const start = copies.startOf(table.name, tables);
      return ownRows.rowsFor(table, count, start && (await tables.rowsIn(start)));
    },
    copy: async (read) => {
      if (copies.areRead(model, tables)) copies.take(await read());
    },
    note: (gap) => {
      // A question that the end cuts off says nothing of the data.
      if (!isClosed) gaps.add(gap);
    },
    gaps: () => [...gaps],
    close: async () => {
      isClosed = true;
      await database.close();
    }
  };
}
