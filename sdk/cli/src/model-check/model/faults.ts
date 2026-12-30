/** Why a question to the data model fails, in words an engineer can act on. */

import { posix } from "node:path";
import { fieldsNamedIn, type Named, type Question } from "../asks/question.js";
import { addsUpRows } from "../sql/query.js";
import { isWithout } from "../sql/sources.js";
import { halfOpen, isWord, sqlTokens } from "../sql/tokens.js";
import {
  askedThrough,
  type Broken,
  type DataModel,
  type Field,
  peersIn,
  putTo,
  type Topic,
  type View
} from "./data-model.js";
import type { Definitions } from "./definitions.js";
import type { Engine } from "./engine.js";
import { nearest } from "./nearest.js";

export interface Fault {
  about: "field" | "view" | "topic" | "database" | "entity" | "group of peers";
  /** Its name: `item_sales.units_sold`. */
  asked: string;
  /** What is wrong with it. */
  why: string;
  /** The name that was probably meant. */
  meant?: string;
  /** Where in the data model the fault is, when it is not in the app. */
  file?: { path: string; line?: number };
}

/** What questions are put to. */
export interface Judge {
  engine: Engine;
  model: DataModel;
  definitions: Definitions;
}

/** Why the platform refuses the view or the topic of that name. */
const refusedFor = (model: DataModel, about: Broken["about"], name: string): Broken | undefined =>
  model.broken.find((each) => each.about === about && each.name === name);

/** `fields` are all those asked of the view that does not exist. */
function noView(model: DataModel, topic: Topic, view: string, fields: readonly string[]): Fault {
  const fault = { about: "view" as const, asked: view };
  const file = refusedFor(model, "view", view);
  if (file) return { ...fault, why: file.why, file };
  const inTopic = topic.views.find((name) => {
    const other = model.views.get(name);
    return fields.every((each) => other?.dimensions.has(each) || other?.measures.has(each));
  });
  const meant = inTopic ?? nearest(view, model.views.keys());
  return { ...fault, why: "there is no such view", ...(meant && { meant }) };
}

/** A field without its view: the platform does not look for it in the topic's. */
function bareField(model: DataModel, { views, baseView }: Topic, name: string): Fault {
  const owners = [...(baseView ? [baseView] : []), ...views];
  const owner = owners.find((view) => {
    const { dimensions, measures } = model.views.get(view) ?? {};
    return dimensions?.has(name) || measures?.has(name);
  });
  return {
    about: "field",
    asked: name,
    why: "the view is not named with it",
    ...(owner && { meant: `${owner}.${name}` })
  };
}

const NAMED: Record<Field["kind"], string> = { dimension: "a dimension", measure: "a measure" };

function noField(view: View, name: string, kind: Named["kind"]): Fault | undefined {
  const { dimensions, measures } = view;
  const known = [dimensions.get(name), measures.get(name)].filter((field) => field !== undefined);
  if (known.some((field) => kind === "either" || kind === field.kind)) return undefined;
  const field = { about: "field" as const, asked: `${view.name}.${name}` };
  const [other] = known;
  if (other && kind !== "either") {
    return { ...field, why: `it is ${NAMED[other.kind]}, asked for as ${NAMED[kind]}` };
  }
  const likely = kind === "measure" ? [measures, dimensions] : [dimensions, measures];
  const near = nearest(
    name,
    likely.flatMap((fields) => [...fields.keys()])
  );
  return {
    ...field,
    why: `no such field in \`${view.name}\``,
    ...(near && { meant: `${view.name}.${near}` })
  };
}

function missingFrom(model: DataModel, question: Question, topic: Topic): Fault[] {
  const faults = new Map<string, Fault>();
  const noSuchView = new Map<string, Set<string>>();
  for (const { name, kind, isBare } of fieldsNamedIn(question)) {
    const [view = "", field = ""] = name.split(".");
    const known = model.views.get(view);
    if (known) {
      const fault = noField(known, field, kind);
      if (fault) faults.set(fault.asked, fault);
    } else if (name.includes(".") && !isBare) {
      noSuchView.set(view, (noSuchView.get(view) ?? new Set()).add(field));
    } else {
      const bare = field || name;
      faults.set(bare, bareField(model, topic, bare));
    }
  }
  return [
    ...faults.values(),
    ...[...noSuchView].map(([view, fields]) => noView(model, topic, view, [...fields]))
  ];
}

function noTopic(model: DataModel, name: string): Fault {
  const topic = { about: "topic" as const, asked: name };
  const file = refusedFor(model, "topic", name);
  if (file) return { ...topic, why: file.why, file };
  const near = nearest(name, model.topics.keys());
  return { ...topic, why: "there is no such topic", ...(near && { meant: near }) };
}

/** A comparison names the kind of thing that is compared, and how the peers of each are picked. */
function noPeers(model: DataModel, question: Question): Fault[] {
  const { entity = "" } = question.peers ?? {};
  const { owners, group } = peersIn(model, question);
  if (entity === "") return [];
  const lacks = (about: Fault["about"], asked: string, why: string, among: string[]): Fault[] => {
    const meant = nearest(asked, among);
    return [{ about, asked, why, ...(meant && { meant }) }];
  };
  if (owners.length === 0) {
    const all = [...model.views.values()].flatMap(({ entities }) => entities);
    const names = all.map(({ name }) => name);
    return lacks("entity", entity, "no view has such an entity", names);
  }
  const groups = owners.flatMap((owner) => Object.keys(owner.entity.groups));
  if (group === undefined) {
    const why = "it has no usual group of peers, and the app names none";
    return question.measures.flatMap((name) => lacks("field", name, why, []));
  }
  if (groups.includes(group)) return [];
  return lacks("group of peers", group, `\`${entity}\` has no such group`, groups);
}

/** The platform connects to a database by the name it has in the workspace's settings. */
function noDatabase(topic: Topic, { model, definitions }: Judge): Fault | undefined {
  const view = askedThrough(model, topic);
  const name = view?.datasource;
  if (!name || model.databases.has(name)) return undefined;
  const fault = { about: "database" as const, asked: name };
  const unread = model.broken.find(({ path }) => path === model.config);
  if (unread) return { ...fault, why: unread.why, file: unread };
  const file = { path: view.path, line: definitions.linesOf(view.path).at("datasource") };
  return { ...fault, why: `${posix.basename(model.config)} has no such database`, file };
}

/** The views whose own SQL stands in that of a question. */
const viewsIn = (sql: string, { views }: DataModel): View[] =>
  [...views.values()].filter((view) => view.sql && sql.includes(view.sql.trim()));

const REFUSED = "the warehouse refuses `AS MATERIALIZED` to people who use an app";

/**
 * An app's questions run under a credential that may only read, and Airhouse
 * holds those to stricter rules than the ones a view's author works under. Of
 * its rules (`read_only.rs`) this is the one that views have run into.
 */
function refusedToReaders({ name, path, sql = "" }: View, { definitions }: Judge): Fault[] {
  const tokens = sqlTokens(sql);
  const at = tokens.findIndex(
    (token, i) => isWord(token, "as") && isWord(tokens[i + 1], "materialized")
  );
  if (at < 0) return [];
  const line = definitions.linesOf(path).inText(tokens[at]?.start ?? 0, "sql");
  return [{ about: "view", asked: name, why: REFUSED, file: { path, line } }];
}

const HALF = "a bracket in its SQL has no other half";

function halfWritten({ name, path, sql = "" }: View, { definitions }: Judge): Fault[] {
  const bracket = halfOpen(sqlTokens(sql));
  if (!bracket) return [];
  const line = definitions.linesOf(path).inText(bracket.start, "sql");
  return [{ about: "view", asked: name, why: HALF, file: { path, line } }];
}

/** These put all rows of a formula into one value; the other types leave that to the formula. */
const ADDS_UP = /^(?:count|sum|average|min|max|median|count_distinct|count_distinct_approx)$/;

/** Why no database can work out a formula, whatever it holds. */
function wrongIn(type: string, formula: string): string | undefined {
  const tokens = sqlTokens(formula);
  if (halfOpen(tokens)) return HALF;
  if (!ADDS_UP.test(type) || !addsUpRows(tokens)) return undefined;
  return `its formula adds up all rows itself, and \`type: ${type}\` cannot do that again`;
}

function wrongFormulas(question: Question, { model, definitions }: Judge): Fault[] {
  return fieldsNamedIn(question).flatMap(({ name }) => {
    const [owner = "", own = ""] = name.split(".");
    const { path = "", measures, dimensions } = model.views.get(owner) ?? {};
    const field = measures?.get(own) ?? dimensions?.get(own);
    const formula = field?.written.expr;
    const why = field && typeof formula === "string" ? wrongIn(field.type, formula) : undefined;
    if (!field || !why) return [];
    const line = definitions.linesOf(path).at(`${field.kind}s`, { named: own }, "expr");
    return [{ about: "field", asked: name, why, file: { path, line } }];
  });
}

/** Words that could be the name of a column and are none. */
const NO_COLUMN = /^(?:true|false|null|current_\w+)$/;

/** Fields that only pass on a column which the SQL of their view does not give. */
function lacksColumns(question: Question, { model, definitions }: Judge): Fault[] {
  return fieldsNamedIn(question).flatMap(({ name }) => {
    const [owner = "", own = ""] = name.split(".");
    const view = model.views.get(owner);
    const field = view?.dimensions.get(own) ?? view?.measures.get(own);
    if (!view?.sql || !field) return [];
    const { expr = field.kind === "dimension" ? own : "" } = field.written;
    const column = typeof expr === "string" ? expr.toLowerCase() : "";
    if (!/^[a-z_]\w*$/.test(column) || NO_COLUMN.test(column)) return [];
    if (!isWithout(definitions.viewOf(view), column)) return [];
    const why = `the SQL behind it has no column \`${column}\``;
    const line = definitions.linesOf(view.path).at(`${field.kind}s`, { named: own });
    return [{ about: "field", asked: name, why, file: { path: view.path, line } }];
  });
}

/** Everything that makes `question` fail; empty when it is answered. */
export function faultsOf(question: Question, judge: Judge): Fault[] {
  const { model, engine } = judge;
  const topic = putTo(model, question);
  if (!topic) return [noTopic(model, question.topic)];
  const missing = [...missingFrom(model, question, topic), ...noPeers(model, question)];
  if (missing.length > 0) return missing;
  const answer = engine.ask(model, question);
  if ("refused" in answer) {
    // What follows the first sentence is advice for whoever wrote the query.
    const [why = ""] = answer.refused.split(/(?<=\w\W?)\. /);
    const about = question.peers ? "view" : "topic";
    return [{ about, asked: topic.name, why, file: { path: topic.path } }];
  }
  const nowhere = noDatabase(topic, judge);
  if (nowhere) return [nowhere];
  const views = viewsIn(answer.sql, model);
  // The rules are Airhouse's, and hold for no other database.
  const refused =
    answer.dialect === "duckdb" ? views.flatMap((view) => refusedToReaders(view, judge)) : [];
  const wrong = [
    ...views.flatMap((view) => halfWritten(view, judge)),
    ...wrongFormulas(question, judge)
  ];
  const all = [...refused, ...wrong];
  return all.length > 0 ? all : lacksColumns(question, judge);
}
