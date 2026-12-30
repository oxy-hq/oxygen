/**
 * An app's own tables, on this machine: its own migrations make them in a
 * Postgres that lives in memory, and rows of the made-up world fill them,
 * parents before the tables that point at them.
 *
 * A table its migrations already put rows into is left as they made it. What
 * cannot be filled is said, with the reason.
 */

import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { writerSchema } from "@oxy-hq/sdk/testing";
import type { LocalApp } from "../local-app/app.js";
import { quoted } from "./database.js";
import { Filler, type Parents } from "./own-tables-fit.js";
import { type Place, placesFor } from "./own-tables-places.js";
import { kindOf, shapeOf, shareWords, wordsFor } from "./own-tables-rows.js";
import { type OwnRule, type OwnTable, tablesIn } from "./own-tables-shape.js";
import { Store } from "./own-tables-store.js";
import type { World } from "./world.js";

export interface FilledTable {
  name: string;
  rows: number;
  /** Its migrations put the rows there. */
  byMigrations?: boolean;
  /** Why it is empty. */
  refused?: string;
}

export interface OwnTables {
  store: Store;
  tables: FilledTable[];
  /** The organization's stores, which its rows point at. */
  places: Place[];
  /** Whether Postgres refused a row for the sake of one that was saved here, and not made up. */
  isSavedBefore(refusal: string): boolean;
  /** Migrations that did not run here, and tables that are empty. */
  gaps: string[];
}

/** Enough to fill a screen and to page through a list. */
const ROWS = 40;
/** What an app remembers about itself, not about its business. */
const BOOKKEEPING = /migration|schema_version/;

/**
 * The `.sql` files of the folder the manifest names, in the order the platform
 * runs them: for the app's own tables, or for those it makes in the warehouse.
 */
export function migrationsIn(
  { built, dir, manifest }: LocalApp,
  of: "migrations" | "airhouseMigrations" = "migrations"
): Array<{ name: string; sql: string }> {
  const named = (manifest[of] as { dir?: string } | undefined)?.dir;
  if (!named) return [];
  const places = [join(built, named), join(dir, "public", named), join(dir, named)];
  const folder = places.find((place) => existsSync(place) && statSync(place).isDirectory());
  if (!folder) return [];
  return readdirSync(folder)
    .filter((name) => name.endsWith(".sql"))
    .sort()
    .map((name) => ({ name, sql: readFileSync(join(folder, name), "utf8") }));
}

/** Tables another one points at come before it. */
function parentsFirst(tables: OwnTable[]): OwnTable[] {
  const done = new Set<OwnTable>();
  const visit = (table: OwnTable, on: OwnTable[]): void => {
    if (done.has(table) || on.includes(table)) return;
    const parents = tables.filter(({ name }) => table.rules.some(({ to }) => to === name));
    for (const parent of parents) visit(parent, [...on, table]);
    done.add(table);
  };
  for (const table of tables) visit(table, []);
  return [...done];
}

const firstLine = (cause: unknown): string => String((cause as Error).message).split("\n")[0] ?? "";

/** Each file is all or nothing, as on the platform. */
async function migrate(store: Store, app: LocalApp): Promise<string[]> {
  const gaps: string[] = [];
  for (const { name, sql } of migrationsIn(app)) {
    try {
      await store.pg.exec(`BEGIN;\n${sql}\n;COMMIT`);
    } catch (cause) {
      await store.pg.exec("ROLLBACK");
      gaps.push(`its migration ${name} does not run here: ${firstLine(cause)}`);
    }
  }
  return gaps;
}

/** The keys the rows of `table` can point at, by the rule that says so. */
async function parentsOf(store: Store, table: OwnTable): Promise<Parents> {
  const keys = new Map<OwnRule, Array<Array<string | null>>>();
  for (const rule of table.rules) {
    if (!rule.to || rule.to === table.name) continue;
    const columns = rule.toColumns.map((column) => `${quoted(column)}::text`).join(", ");
    const { rows } = await store.pg.query<Array<string | null>>(
      `SELECT ${columns} FROM ${quoted(rule.to)} ORDER BY ${columns}`,
      [],
      { rowMode: "array" }
    );
    keys.set(rule, rows);
  }
  return keys;
}

/** The table `table` cannot do without and that has no rows. */
const missingFor = ({ columns }: OwnTable, parents: Parents): string | undefined =>
  [...parents].find(
    ([rule, rows]) =>
      !rows.length && columns.some(({ name, nullable }) => !nullable && rule.columns.includes(name))
  )?.[0].to;

/**
 * A document the table has to have, such as the terms of a contract: only the
 * app knows its shape, and a page may break on an empty one. What reads as many
 * of something is a list, and an empty list is fine.
 */
const documentIn = ({ columns, rules }: OwnTable): string | undefined =>
  columns.find(
    ({ name, type, nullable, hasDefault }) =>
      type.startsWith("json") &&
      !nullable &&
      !hasDefault &&
      !name.endsWith("s") &&
      !rules.some(({ columns: on }) => on.includes(name))
  )?.name;

/** What a row holds as a list whose entries only the app knows, such as the questions of a form. */
const listsIn = ({ name, columns }: OwnTable): string[] =>
  columns
    .filter((one) => one.type.startsWith("json") && !one.nullable && !kindOf(one))
    .map((one) => `${name}.${one.name}`);

/** `submitted` tells of a submission, and `shipped` of a shipment. */
const tellsOf = (word: string, table: string): boolean =>
  table.split("_").some((part) => word.length > 3 && part.startsWith(word.slice(0, 4)));

/**
 * Where only one row may point at another, the state of that one says whether
 * it does: what is `submitted` has its submission, and what is `open` is left
 * for the person at the demo to submit.
 */
async function heedStates(store: Store, { name, rules }: OwnTable, all: OwnTable[]): Promise<void> {
  const isOnly = (on: string[]) =>
    on.length === 1 && rules.some((one) => one.kind === "unique" && one.columns.join() === on[0]);
  for (const { to, columns, toColumns } of rules.filter((rule) => isOnly(rule.columns))) {
    const other = all.find((table) => table.name === to);
    const [own, key] = [quoted(columns[0] as string), quoted(toColumns[0] ?? "id")];
    for (const state of other?.columns ?? []) {
      const words = wordsFor(other as OwnTable, state).filter((word) => tellsOf(word, name));
      const sql =
        `UPDATE ${quoted(name)} SET ${own} = NULL FROM ${quoted(to as string)} o ` +
        `WHERE ${quoted(name)}.${own} = o.${key} AND o.${quoted(state.name)}::text <> ALL($1)`;
      // Not where a row has to point at one.
      if (words.length) await store.pg.query(sql, [words]).catch(() => undefined);
    }
  }
}

async function fill(store: Store, table: OwnTable, world: World): Promise<FilledTable> {
  const { name } = table;
  const { rows: there } = await store.pg.query<{ n: number }>(
    `SELECT count(*)::int AS n FROM ${quoted(name)}`
  );
  const rows = there[0]?.n ?? 0;
  if (rows > 0) return { name, rows, byMigrations: true };
  const document = documentIn(table);
  if (document) return { name, rows, refused: `only the app knows what goes in ${document}` };
  const parents = await parentsOf(store, table);
  const needs = missingFor(table, parents);
  if (needs) return { name, rows, refused: `it needs ${needs}, which is empty` };
  const shape = shapeOf(table);
  const made = shape.columns.length ? await world.rowsFor(shape, ROWS) : [{}];
  const { added, refused } = await new Filler(store.pg, table, parents).fill(made);
  return added ? { name, rows: added } : { name, rows, refused: refused ?? "no rows" };
}

/** The keys of the rows there are, and their columns, as Postgres names one that is taken. */
async function keysIn({ pg }: Store, tables: OwnTable[]): Promise<Set<string>> {
  const keys = new Set<string>();
  for (const { name, rules } of tables) {
    for (const { columns } of rules.filter(({ kind }) => /primary|unique/.test(kind))) {
      const { rows } = await pg.query<{ key: string }>(
        `SELECT concat_ws(', ', ${columns.map(quoted).join()}) AS key FROM ${quoted(name)}`
      );
      keys.add(`(${columns.join(", ")})`);
      for (const { key } of rows) keys.add(`(${columns.join(", ")})=(${key})`);
    }
  }
  return keys;
}

/** Whether `app` keeps anything in a store of its own. */
const keepsTables = ({ manifest }: LocalApp): boolean =>
  manifest.migrations !== undefined ||
  Object.values(
    (manifest.functions ?? {}) as Record<string, { oltp?: { enabled?: boolean } }>
  ).some((declared) => declared?.oltp?.enabled);

/**
 * The tables `app` has of its own, filled out of `world`; `undefined` when it
 * has none.
 */
export async function ownTables(app: LocalApp, world: World): Promise<OwnTables | undefined> {
  const schema = writerSchema(app.slug);
  if (!schema || !keepsTables(app)) return undefined;
  const store = await Store.open(schema);
  const gaps = await migrate(store, app);
  const made = (await tablesIn(store.pg, schema)).filter(({ name }) => !BOOKKEEPING.test(name));
  shareWords(made);
  const places = await placesFor(app, world);
  const tables: FilledTable[] = [];
  for (const table of parentsFirst(made)) {
    const filled = await fill(store, table, world);
    if (!filled.byMigrations) await heedStates(store, table, made);
    tables.push(filled);
  }
  const empty = tables.flatMap(({ name, refused }) =>
    refused ? [`its table ${name} is empty: ${refused}`] : []
  );
  const isMade = (name: string) =>
    tables.some((one) => one.name === name && one.rows > 0 && !one.byMigrations);
  const lists = made.filter(({ name }) => isMade(name)).flatMap(listsIn);
  const more = lists.length > 3 ? ` and ${lists.length - 3} more` : "";
  if (lists.length)
    empty.push(`the entries of ${lists.slice(0, 3).join(", ")}${more}, which only the app knows`);
  const keys = await keysIn(store, made);
  const isSavedBefore = (refusal: string): boolean => {
    const [, key = "", columns = ""] = /Key ((\(.*?\))=\(.*\)) already exists/.exec(refusal) ?? [];
    return keys.has(columns) && !keys.has(key);
  };
  return { store, tables, places, isSavedBefore, gaps: [...gaps, ...empty] };
}
