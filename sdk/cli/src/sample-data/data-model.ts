/**
 * The data model an app reads, out of its workspace's files: views (what is in
 * a table), topics (which views a question may use), and which kind of
 * database each one names.
 */

import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";
import { parse } from "yaml";
import { messageOf } from "../local-app/answers.js";
import { inTexts } from "../model-check/model/data-model.js";
import { fromClickHouse } from "./clickhouse-words.js";
import { asText } from "./json-texts.js";

export interface Dimension {
  name: string;
  type: string;
  expr: string;
  description: string;
  samples: string[];
  synonyms: string[];
}

export interface Measure {
  name: string;
  /** `sum`, `average`, `count` …: whether it adds up. */
  type: string;
  expr?: string;
  description: string;
  filters: string[];
}

export interface Entity {
  name: string;
  /** This view is the entity's own table; else a row only points at it. */
  primary: boolean;
  keys: string[];
}

export interface View {
  name: string;
  description: string;
  /** The table it reads, unless it has `sql` of its own. */
  table?: string;
  sql?: string;
  /** The kind of its database: `airhouse_managed`, `clickhouse` … */
  database?: string;
  entities: Entity[];
  dimensions: Dimension[];
  measures: Measure[];
  /** As its file says it, for the engine that compiles questions. */
  written: Record<string, unknown>;
}

export interface Filter {
  field: string;
  op?: string;
  value?: unknown;
  values?: unknown[];
  from?: unknown;
  to?: unknown;
}

export interface Topic {
  name: string;
  views: string[];
  baseView?: string;
  /** Put on every question to the topic. */
  filters: Filter[];
}

export interface DataModel {
  views: Map<string, View>;
  topics: Map<string, Topic>;
  /** The kind of each database of the workspace, by name: `clickhouse`, `duckdb` … */
  databases: Map<string, string>;
  defaultDatabase?: string;
}

type Written = Record<string, unknown>;

const list = (value: unknown): Written[] => (Array.isArray(value) ? (value as Written[]) : []);
const text = (value: unknown): string => asText(value ?? "");
const optional = (value: unknown): string | undefined => text(value) || undefined;

/** Folders the platform does not look for a data model in either. */
const SKIPPED = /^\.|^(node_modules|target|dist|build)$/;

/** The files under `dir` with a name such as `wanted`, always in the same order. */
export function filesUnder(dir: string, wanted: RegExp, skipped: RegExp): string[] {
  if (!existsSync(dir)) return [];
  return readdirSync(dir, { withFileTypes: true })
    .sort((a, b) => (a.name < b.name ? -1 : 1))
    .flatMap((entry) => {
      const at = join(dir, entry.name);
      if (!entry.isDirectory()) return wanted.test(entry.name) ? [at] : [];
      return skipped.test(entry.name) ? [] : filesUnder(at, wanted, skipped);
    });
}

const filterTexts = (measure: Written): string[] =>
  list(measure.filters).map((one) =>
    typeof one === "string" ? one : text(Object(one).expr ?? "true")
  );

function entityOf(entity: Written): Entity {
  const keys = Array.isArray(entity.keys) ? entity.keys : [entity.key];
  return {
    name: text(entity.name),
    primary: entity.type === "primary",
    keys: keys.filter(Boolean).map(text)
  };
}

/** One field of a view over ClickHouse, in the words of the database the made-up rows live in. */
function inWordsHere(field: Written): Written {
  const said = (sql: unknown): unknown => (typeof sql === "string" ? fromClickHouse(sql) : sql);
  const filters = Array.isArray(field.filters) && {
    filters: field.filters.map((one) =>
      typeof one === "string" ? said(one) : { ...one, expr: said(one?.expr) }
    )
  };
  return { ...field, ...(field.expr !== undefined && { expr: said(field.expr) }), ...filters };
}

export function viewOf(view: Written): View {
  // Spellings the platform takes and the engine does not.
  const measures = list(view.measures).map((measure) =>
    inTexts(measure.type === "avg" ? { ...measure, type: "average" } : measure)
  );
  const dimensions = list(view.dimensions).map(inTexts);
  return {
    name: text(view.name),
    description: text(view.description),
    table: optional(view.table),
    sql: optional(view.sql),
    entities: list(view.entities).map(entityOf),
    dimensions: dimensions.map((dimension) => ({
      name: text(dimension.name),
      type: text(dimension.type) || "string",
      expr: text(dimension.expr ?? dimension.name),
      description: text(dimension.description),
      samples: list(dimension.samples).map(text),
      synonyms: list(dimension.synonyms).map(text)
    })),
    measures: measures.map((measure) => ({
      name: text(measure.name),
      type: text(measure.type),
      expr: optional(measure.expr),
      description: text(measure.description),
      filters: filterTexts(measure)
    })),
    written: { ...view, dimensions, measures }
  };
}

/** A topic writes `eq: { value: 10 }` where a question says `op: "eq", value: 10`. */
function filterOf({ field, ...said }: Written): Filter {
  const [[op, held] = []] = Object.entries(said);
  return { field: text(field), op, ...(held as Partial<Filter>) };
}

const topicOf = (topic: Written): Topic => ({
  name: text(topic.name),
  views: list(topic.views).map(text),
  baseView: optional(topic.base_view),
  filters: list(topic.default_filters).map(filterOf)
});

const named = <T extends { name: string }>(all: T[]): Map<string, T> =>
  new Map(all.map((one) => [one.name, one]));

/** The lists whose entries are maps. */
const OF_MAPS = ["entities", "dimensions", "measures", "default_filters", "databases"];

function read(file: string): Written {
  try {
    const written = (parse(readFileSync(file, "utf8")) ?? {}) as Written;
    const isStray = (entry: unknown): boolean => Object(entry) !== entry;
    const key = OF_MAPS.find((each) => list(written[each]).some(isStray));
    if (key) throw new Error(`an entry of \`${key}\` is empty, or only a word`);
    return written;
  } catch (cause) {
    throw new Error(`${relative("", file)}: ${messageOf(cause)}`, { cause });
  }
}

/** What the workspace in `dir` says of its databases. */
export function databasesIn(
  dir: string | undefined
): Pick<DataModel, "databases" | "defaultDatabase"> {
  const file = dir && join(dir, "config.yml");
  const { databases, defaults }: Written = file && existsSync(file) ? read(file) : {};
  return {
    databases: new Map(list(databases).map(({ name, type }) => [text(name), text(type)])),
    defaultDatabase: optional((defaults as Written | undefined)?.database)
  };
}

/** The data model of the workspace in `dir`; an empty one when there is no workspace. */
export function loadDataModel(dir: string | undefined): DataModel {
  const found = (wanted: RegExp): Written[] =>
    dir ? filesUnder(join(dir, "semantics"), wanted, SKIPPED).map(read) : [];
  const { databases, defaultDatabase } = databasesIn(dir);
  const readable = (view: Written): View => {
    const database = databases.get(text(view.datasource ?? view.data_source ?? defaultDatabase));
    if (database !== "clickhouse") return { ...viewOf(view), database };
    const dimensions = list(view.dimensions).map(inWordsHere);
    const measures = list(view.measures).map(inWordsHere);
    return { ...viewOf({ ...view, dimensions, measures }), database };
  };
  return {
    views: named(found(/\.view\.yml$/).map(readable)),
    topics: named(found(/\.topic\.yml$/).map(topicOf)),
    databases,
    defaultDatabase
  };
}
