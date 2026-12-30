/**
 * A made-up data model in a folder of its own, and the world of rows that is
 * made from it.
 */

import { mkdirSync, mkdtempSync, realpathSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { afterAll, beforeAll } from "vitest";
import { type LocalApp, localApp } from "../local-app/app.js";
import { type MadeWorld, makeWorld } from "./make-world.js";
import type { Question } from "./questions.js";

/** Friday 25 December 2026, in the evening. */
export const CHRISTMAS = Date.UTC(2026, 11, 25, 18);

/** What a file says of a column: its type alone, or more. */
type Said = string | Record<string, unknown>;

export interface OwnView {
  description?: string;
  /** The thing its rows are, and the column with its key. */
  primary?: Record<string, string>;
  /** The things its rows name, and the columns with their keys. */
  foreign?: Record<string, string>;
  dimensions?: Record<string, Said>;
  measures?: Record<string, Said>;
  /** The view's own SQL, instead of a table of its name. */
  sql?: string;
  /** The table, where it is another one than that of its name. */
  table?: string;
}

export interface OwnModel {
  views: Record<string, OwnView>;
  /** What a topic filters every question by, as its file writes it, by the topic's name. */
  filters?: Record<string, object[]>;
  /** The app's own files, by path. */
  files?: Record<string, string>;
  /** More for `oxy-app.json`. */
  manifest?: object;
  /** The kind of the workspace's database. */
  database?: string;
}

/** Columns that hold text, of which nothing more is said. */
export const texts = (...names: string[]): Record<string, string> =>
  Object.fromEntries(names.map((name) => [name, "string"]));

/** Measures that add up a column of their name. */
export const sums = (...names: string[]): Record<string, string> =>
  Object.fromEntries(names.map((name) => [name, "sum"]));

const columns = (all: Record<string, Said> = {}): object[] =>
  Object.entries(all).map(([name, said]) => ({
    name,
    expr: name,
    ...(typeof said === "string" ? { type: said } : said)
  }));

const entities = (all: Record<string, string> = {}, type: string): object[] =>
  Object.entries(all).map(([name, key]) => ({ name, type, key }));

const viewFile = (name: string, view: OwnView): object => ({
  name,
  description: view.description ?? name,
  ...(view.sql ? { sql: view.sql } : { table: view.table ?? `shop.${name}` }),
  entities: [...entities(view.primary, "primary"), ...entities(view.foreign, "foreign")],
  dimensions: columns(view.dimensions),
  measures: columns(view.measures)
});

/** Writes the model down as a workspace has it, with one app in it. */
export function ownModel({ views, filters = {}, files = {}, ...more }: OwnModel): LocalApp {
  const top = realpathSync(mkdtempSync(join(tmpdir(), "own-model-")));
  const write = (path: string, content: string | object): void => {
    mkdirSync(dirname(join(top, path)), { recursive: true });
    // JSON is YAML, too.
    writeFileSync(
      join(top, path),
      typeof content === "string" ? content : JSON.stringify(content, null, 2)
    );
  };
  const type = more.database ?? "duckdb";
  write("config.yml", { databases: [{ name: "shop", type }], defaults: { database: "shop" } });
  const things = Object.keys(views).filter((name) => views[name]?.primary);
  for (const [name, view] of Object.entries(views)) {
    write(`semantics/views/${name}.view.yml`, viewFile(name, view));
    // Each view has a topic of its name, which knows the tables of all things as well.
    write(`semantics/topics/${name}.topic.yml`, {
      name,
      base_view: name,
      views: [...new Set([name, ...things])],
      default_filters: filters[name] ?? []
    });
  }
  const manifest = { schemaVersion: 2, slug: "shop", orgSlug: "corner-shop", ...more.manifest };
  write("apps/shop/oxy-app.json", manifest);
  for (const [path, text] of Object.entries(files)) write(`apps/shop/${path}`, text);
  return localApp(join(top, "apps", "shop"), top);
}

/** The rows of an answer, each by the names of its columns, without the view's. */
export type Row = Record<string, unknown>;

export const setOf = (rows: Row[], name: string): Set<unknown> =>
  new Set(rows.map((row) => row[name]));
export const numbers = (rows: Row[], name: string): number[] =>
  rows.map((row) => Number(row[name]));
/** All of them together, in whole cents: a sum of cents is off by less than one. */
export const total = (rows: Row[], name: string): number =>
  Math.round(numbers(rows, name).reduce((all, one) => all + one, 0) * 100) / 100;
/** The rows that have each value of the column `name`. */
export function grouped(rows: Row[], name: string): Map<unknown, Row[]> {
  const groups = new Map<unknown, Row[]>();
  for (const row of rows) groups.set(row[name], [...(groups.get(row[name]) ?? []), row]);
  return groups;
}

/** A world with a shorter way to ask it. */
export interface OwnWorld extends MadeWorld {
  /** Asks the topic `view` for its own columns `by`, and for what is measured of each. */
  ask(view: string, by: string[], measures?: string[], more?: Question): Promise<Row[]>;
  /** What a text of SQL reads. */
  read(sql: string): Promise<Row[]>;
}

const asRows = ({ columns: names, rows }: { columns: string[]; rows: unknown[][] }): Row[] =>
  rows.map((row) =>
    Object.fromEntries(row.map((value, at) => [names[at]?.split("__").at(-1), value]))
  );

/** The world made from the model, at `now`. */
export async function ownWorld(model: OwnModel, now = CHRISTMAS): Promise<OwnWorld> {
  const world = await makeWorld(ownModel(model), { now });
  const of = (view: string, names: string[]): string[] =>
    names.map((name) => (name.includes(".") ? name : `${view}.${name}`));
  return {
    ...world,
    ask: async (view, by, measures = [], more = {}) =>
      asRows(
        await world.semantic({
          topic: view,
          dimensions: of(view, by),
          measures: of(view, measures),
          ...more
        })
      ),
    read: async (sql) => asRows(await world.sql({ sql }))
  };
}

/** One world for all tests of a file: made before the first and closed after the last. */
export function sharedWorld(model: OwnModel): Omit<OwnWorld, "close"> {
  let world: OwnWorld;
  beforeAll(async () => {
    world = await ownWorld(model);
  });
  afterAll(() => world.close());
  return new Proxy({} as OwnWorld, { get: (_, name: keyof OwnWorld) => world[name] });
}
