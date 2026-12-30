/**
 * The data model of a workspace: its views and its topics, read from their
 * files the way the platform reads them. A file the platform cannot read is
 * named, with what is wrong, and the rest is read all the same.
 */

import { posix } from "node:path";
import { LineCounter, parseDocument } from "yaml";
import type { Question } from "../asks/question.js";
import type { SourceFiles } from "../run/resolve.js";

export type Written = Record<string, unknown>;

/** What a question can ask of a view: a column to split by, or a number. */
export interface Field {
  name: string;
  kind: "dimension" | "measure";
  type: string;
  written: Written;
}

export interface Entity {
  name: string;
  /** This view is the entity's own; else a row only points at it. */
  primary: boolean;
  /** The dimensions that tell one from another. */
  keys: string[];
  /** By its name, how each group of peers is picked: which others one is compared with. */
  groups: Written;
}

export interface View {
  name: string;
  path: string;
  /** The database it reads. */
  datasource?: string;
  table?: string;
  sql?: string;
  entities: Entity[];
  dimensions: Map<string, Field>;
  measures: Map<string, Field>;
  /** The sums that are worked out ahead of any question. */
  rollups: Written[];
  /** What a view that has one of them too can be joined by: its entities and what they are part of. */
  joinsBy: ReadonlySet<string>;
  /** What it cannot be read without: `items` for `{{ items.unit_cost }}`, and what its entities are part of. */
  pointsAt: ReadonlySet<string>;
  /** What the engine is given: the file, without what no question needs. */
  text: string;
  /** All that the file says. */
  whole: string;
}

export interface Topic {
  name: string;
  path: string;
  views: string[];
  baseView?: string;
  /** Put on every question to the topic. */
  filters: Written[];
  /** What the engine is given: the file, without what no question needs. */
  text: string;
  /** All that the file says. */
  whole: string;
}

/** Something for which the platform refuses the data model as a whole. */
export interface Broken {
  about: "view" | "topic" | "model";
  /** The view or the topic; what its file is called, when that cannot be read. */
  name: string;
  path: string;
  line?: number;
  why: string;
}

/** A database, as the workspace's `config.yml` declares it. */
export interface Database {
  name: string;
  type: string;
  /** Its kind, as the engine calls it: `duckdb`, `clickhouse` … */
  dialect: string;
  /** All else that is said of it. It can hold a password, so it is compared and never shown. */
  settings: string;
}

export interface DataModel {
  /** The workspace's folder, from the top of the repository. */
  dir: string;
  /** Its settings file. */
  config: string;
  views: Map<string, View>;
  topics: Map<string, Topic>;
  broken: Broken[];
  /**
   * Views and topics that every question here can be put to, and that the platform refuses all the
   * same: for words for people that nobody can read, or for a field that is gone.
   */
  misspelt: Broken[];
  databases: Map<string, Database>;
}

/** The platform takes nothing from these folders either, and no file that calls itself a test. */
const SKIPPED = /(?:^|\/)(?:\.[^/]*|node_modules|target|dist|build)\/|\.test\.[^/]*$/;
/** It reads no `.yaml`. */
const readAs = (ending: RegExp) => (path: string) => ending.test(path) && !SKIPPED.test(path);
const isConfig = readAs(/(?:^|\/)config\.yml$/);
export const isView = readAs(/\.view\.yml$/);
export const isTopic = readAs(/\.topic\.yml$/);

const isMap = (value: unknown): value is Written => typeof value === "object" && value !== null;

export const list = (value: unknown): Written[] =>
  Array.isArray(value) ? value.filter(isMap) : [];

/** A list with every map in it changed. What is no map, or no list, stays: the engine refuses it. */
const inEach = (value: unknown, change: (entry: Written) => Written): unknown =>
  Array.isArray(value) ? value.map((each) => (isMap(each) ? change(each) : each)) : (value ?? []);

/** A word or a number, as a text. */
const text = (value: unknown): string | undefined =>
  (typeof value === "string" && value !== "") || typeof value === "number"
    ? String(value)
    : undefined;

/** Words for people, and what is compared with what: no question needs them. */
const NOT_ASKED = new Set(
  "description label samples synonyms meta binding cohorts default_cohort".split(" ")
);

const without = (written: Written, leave: ReadonlySet<string>): Written =>
  Object.fromEntries(Object.entries(written).filter(([key]) => !leave.has(key)));

/** What of a dimension or a measure is a text, or made of texts. */
const TEXTS = new Set("name expr description samples synonyms meta filters".split(" "));

const asTexts = (value: unknown): unknown => {
  if (Array.isArray(value)) return value.map(asTexts);
  if (!isMap(value)) return /number|boolean/.test(typeof value) ? String(value) : value;
  return Object.fromEntries(Object.entries(value).map(([key, each]) => [key, asTexts(each)]));
};

/** A dimension or a measure for the engine: the platform takes a number or a `true` for a text there. */
export const inTexts = (written: Written): Written =>
  Object.fromEntries(
    Object.entries(written).map(([key, value]) => [key, TEXTS.has(key) ? asTexts(value) : value])
  );

/** A field of another view in a formula. */
const POINTER = /\{\{\s*(\w+)\s*\.\s*\w+\s*\}\}/g;

const field = (kind: Field["kind"], written: Written): [string, Field] => {
  const name = text(written.name) ?? "";
  return [name, { name, kind, type: text(written.type) ?? "", written }];
};

function viewOf(path: string, file: Written): View {
  // Spellings the platform takes and the engine does not.
  const spelled = inEach(file.measures, (measure) =>
    inTexts(measure.type === "avg" ? { ...measure, type: "average" } : measure)
  );
  const measures = list(spelled);
  const dimensions = inEach(file.dimensions, inTexts);
  const written: Written = { ...file, dimensions, measures: spelled };
  const datasource = text(written.datasource) ?? text(written.data_source);
  const { data_source: _, ...whole }: Written = { ...written, datasource };
  // Of two with one name the engine takes the first.
  const isFirst = ({ name }: Written, at: number): boolean =>
    measures.findIndex((each) => each.name === name) === at;
  const asked = (value: unknown): unknown => inEach(value, (each) => without(each, NOT_ASKED));
  // The platform adds a count of rows to every view.
  const count = { name: "__oxy_row_count", type: "count" };
  const forEngine = {
    ...without(whole, NOT_ASKED),
    description: "",
    entities: asked(written.entities),
    dimensions: asked(written.dimensions),
    measures: Array.isArray(spelled) ? [asked(spelled), count].flat() : spelled
  };
  const entities = list(written.entities);
  const parents = entities.flatMap(({ parent }) => text(parent) ?? []);
  const own = JSON.stringify(forEngine);
  return {
    name: text(written.name) ?? "",
    path,
    datasource,
    table: text(written.table),
    sql: text(written.sql),
    entities: entities.map(({ name, type, key, keys, cohorts }) => ({
      name: text(name) ?? "",
      primary: type === "primary",
      keys: [key, ...(Array.isArray(keys) ? keys : [])].flatMap((each) => text(each) ?? []),
      groups: Object(cohorts ?? {})
    })),
    dimensions: new Map(list(written.dimensions).map((each) => field("dimension", each))),
    measures: new Map(measures.filter(isFirst).map((each) => field("measure", each))),
    rollups: list(written.pre_aggregations),
    joinsBy: new Set([...entities.flatMap(({ name }) => text(name) ?? []), ...parents]),
    pointsAt: new Set([...[...own.matchAll(POINTER)].map(([, name = ""]) => name), ...parents]),
    text: own,
    whole: JSON.stringify(whole)
  };
}

const topicOf = (path: string, written: Written): Topic => ({
  name: text(written.name) ?? "",
  path,
  views: Array.isArray(written.views) ? written.views.map(String) : [],
  baseView: text(written.base_view),
  filters: list(written.default_filters),
  text: JSON.stringify({ views: [], ...without(written, NOT_ASKED) }),
  whole: JSON.stringify({ views: [], ...written })
});

type Unread = { broken: Pick<Broken, "line" | "why"> };
type Read = { written: Written } | Unread;

/** Where git writes both sides of a conflict into a file. */
const CONFLICT = /^<{7} /m;

function readYaml(source: string): Read {
  const lines = new LineCounter();
  const document = parseDocument(source, { lineCounter: lines });
  const [error] = document.errors;
  const conflict = error && CONFLICT.exec(source);
  if (conflict) {
    const { line } = lines.linePos(conflict.index);
    return { broken: { line, why: "a merge conflict is left in it" } };
  }
  if (error) {
    const [why = ""] = error.message.split(/ at line |\n/);
    return { broken: { line: lines.linePos(error.pos[0]).line, why } };
  }
  try {
    const written: unknown = document.toJS({ maxAliasCount: -1 });
    return typeof written === "object" && written !== null
      ? { written: written as Written }
      : { broken: { why: "it is empty" } };
  } catch (unresolved) {
    // `*name` of something the file does not have is only found out here.
    return { broken: { why: (unresolved as Error).message } };
  }
}

/** Files read before, by what they hold: two versions of a model share most of theirs. */
export type KnownFiles = Map<string, View | Topic | Read>;

function remembered<T extends View | Topic>(
  known: KnownFiles,
  path: string,
  source: string,
  make: (path: string, written: Written) => T
): T | Unread {
  const key = `${path}\0${source}`;
  const found = known.get(key);
  if (found) return found as T;
  const read = readYaml(source);
  const made = "broken" in read ? read : make(path, read.written);
  known.set(key, made);
  return made;
}

/** The kind of database each name stands for, by what the engine calls it. */
const SAME_AS: Record<string, string> = {
  airhouse: "duckdb",
  airhouse_managed: "duckdb",
  motherduck: "duckdb",
  postgres_managed: "postgres",
  redshift: "postgres"
};

function databasesIn(config: Written): Map<string, Database> {
  return new Map(
    list(config.databases).map(({ name: ownName, type: ownType, ...settings }) => {
      const [name, type] = [String(ownName), String(ownType)];
      const dialect = SAME_AS[type] ?? type;
      return [name, { name, type, dialect, settings: JSON.stringify(settings) }];
    })
  );
}

/** The view whose database all of a topic is asked in: its first one, by the names of the files. */
export const askedThrough = ({ views }: DataModel, topic: Topic): View | undefined =>
  [...views.values()].find(({ name, datasource }) => datasource && topic.views.includes(name));

/** What a question is put to: its topic, or just the view of its number when it compares with peers. */
export function putTo(model: DataModel, question: Question): Topic | undefined {
  const { topic, peers, measures } = question;
  if (!peers) return model.topics.get(topic);
  const [name = ""] = measures[0]?.split(".") ?? [];
  const path = model.views.get(name)?.path ?? "";
  return { name, path, views: [name], filters: [], text: "", whole: "" };
}

/** Where the data model says who the peers in a comparison are: the entity in its views, and the group. */
export function peersIn(
  { views }: DataModel,
  { peers, measures }: Question
): { owners: { view: View; entity: Entity }[]; group?: string } {
  const [name = "", number = ""] = measures[0]?.split(".") ?? [];
  const usual = text(views.get(name)?.measures.get(number)?.written.default_cohort);
  const owners = [...views.values()].flatMap((view) =>
    view.entities.filter((each) => each.name === peers?.entity).map((entity) => ({ view, entity }))
  );
  return { owners, group: peers?.group ?? usual?.split(".").at(-1) };
}

function readModel(files: SourceFiles, dir: string, known: KnownFiles): DataModel {
  const config = posix.join(dir, "config.yml");
  const settings = readYaml(files.read(config) ?? "");
  const model: DataModel = {
    dir,
    config,
    views: new Map(),
    topics: new Map(),
    broken:
      "broken" in settings ? [{ about: "model", name: "", path: config, ...settings.broken }] : [],
    misspelt: [],
    databases: databasesIn("written" in settings ? settings.written : {})
  };
  const add = <T extends View | Topic>(
    about: "view" | "topic",
    path: string,
    into: Map<string, T>,
    make: (path: string, written: Written) => T
  ): void => {
    const made = remembered(known, path, files.read(path) ?? "", make);
    if ("broken" in made) {
      const name = posix.basename(path).replace(/\.\w+\.\w+$/, "");
      return void model.broken.push({ about, name, path, ...made.broken });
    }
    const { name } = made;
    const twin = into.get(name);
    if (!twin) return void into.set(name, made);
    const why = `\`${name}\` is already the name of ${twin.path}`;
    model.broken.push({ about, name, path, why });
  };
  const inside = dir === "." ? "" : `${dir}/`;
  for (const path of files.paths()) {
    if (!path.startsWith(inside)) continue;
    if (isView(path)) add("view", path, model.views, viewOf);
    else if (isTopic(path)) add("topic", path, model.topics, topicOf);
  }
  return model;
}

/** The data models of a repository, by the folder of their workspace. */
export function modelsIn(files: SourceFiles, known: KnownFiles = new Map()): DataModel[] {
  const paths = files.paths();
  const dirs = paths.filter(isConfig).map(posix.dirname);
  return dirs
    .filter((dir) => {
      const semantics = posix.join(dir, "semantics/");
      return paths.some((path) => path.startsWith(semantics));
    })
    .map((dir) => readModel(files, dir, known));
}

/**
 * The model an app reads: the nearest workspace, in a folder above the app or
 * beside one of those.
 */
export function modelNear(models: readonly DataModel[], app: string): DataModel | undefined {
  for (let at = app; ; at = posix.dirname(at)) {
    const found =
      models.find(({ dir }) => dir === at) ?? models.find(({ dir }) => posix.dirname(dir) === at);
    if (found || at === ".") return found;
  }
}
