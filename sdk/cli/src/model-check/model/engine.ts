/** Questions put to a data model through the platform's own engine, the way the platform puts them. */

import { readFileSync } from "node:fs";
import { AIRLAYER, loadTool, toolFile } from "../../local-app/tools.js";
import type { Question } from "../asks/question.js";
import {
  askedThrough,
  type DataModel,
  putTo,
  type Topic,
  type View,
  type Written
} from "./data-model.js";

type Airlayer = typeof import("airlayer");

export interface Answered {
  /** The SQL the warehouse would be sent. */
  sql: string;
  dialect: string;
}

export interface Refused {
  /** Why the platform would refuse, in the engine's words. */
  refused: string;
}

/** The platform's words for the ways to compare, and the engine's. */
const OPERATORS: Record<string, string> = {
  eq: "equals",
  neq: "notEquals",
  gt: "gt",
  gte: "gte",
  lt: "lt",
  lte: "lte",
  in: "equals",
  not_in: "notEquals",
  in_date_range: "inDateRange",
  not_in_date_range: "notInDateRange",
  contains: "contains"
};

const GRANULARITIES = new Set("year quarter month week day hour minute second".split(" "));

/** What a filter compares with is sent beside the SQL, so any value makes the same one. */
const ANY_VALUES = ["2026-11-02", "2026-11-02"];

/** A topic's filter is `{field, eq: {value}}`, a page's is `{field, op}`. */
const operatorIn = (filter: Written): string =>
  Object.keys(filter).find((key) => key in OPERATORS) ?? "";

interface Query {
  dimensions: string[];
  measures: string[];
  filters: { member: string; operator: string; values: string[] }[];
  time_dimensions: { dimension: string; granularity?: string }[];
  order?: { id: string; desc: boolean }[];
  through?: string[];
}

function queryOf(question: Question, topic: Topic): Query {
  // A field without a view is the topic's own. The platform does this for all but what it returns.
  const at = (field: string): string => (field.includes(".") ? field : `${topic.name}.${field}`);
  const filters = [
    ...topic.filters.map((filter) => ({ field: String(filter.field), op: operatorIn(filter) })),
    ...question.filters
  ];
  return {
    dimensions: question.dimensions,
    measures: question.measures,
    filters: filters.map(({ field, op }) => ({
      member: at(field),
      operator: OPERATORS[op] ?? op,
      values: ANY_VALUES.slice(op.endsWith("date_range") ? 0 : 1)
    })),
    time_dimensions: question.times.map(({ dimension, granularity }) => ({
      dimension: at(dimension),
      granularity
    })),
    ...(question.sorted && {
      order: question.sorted.map((field) => ({ id: at(field), desc: false }))
    }),
    ...(topic.baseView && { through: [topic.baseView] })
  };
}

const viewOf = (field: string): string => field.split(".", 1)[0] ?? "";

const shares = (some: ReadonlySet<string>, others: ReadonlySet<string>): boolean =>
  [...some].some((name) => others.has(name));

/** The views that a query names. */
function namedIn(query: Query, { views }: DataModel): View[] {
  const { dimensions, measures, filters, time_dimensions, through = [] } = query;
  const fields = [
    ...dimensions,
    ...measures,
    ...filters.map(({ member }) => member),
    ...time_dimensions.map(({ dimension }) => dimension)
  ];
  return [...fields.map(viewOf), ...through].flatMap((name) => views.get(name) ?? []);
}

/**
 * The views that a query can touch: those it names, those they point at, and,
 * when it joins, every view that could be on the way from one to the other. The
 * engine reads what it is given anew for every query: all would take too long.
 */
function viewsFor(query: Query, model: DataModel): View[] {
  const { views } = model;
  const found = new Set(namedIn(query, model));
  // A set takes new items while it is gone through.
  for (const { pointsAt, joinsBy } of found) {
    const joins = found.size > 1 || pointsAt.size > 0;
    for (const other of views.values()) {
      // `{{ item.name }}` names an entity as well: the views that have it.
      const isPointed = pointsAt.has(other.name) || shares(other.joinsBy, pointsAt);
      if (isPointed || (joins && shares(other.joinsBy, joinsBy))) found.add(other);
    }
  }
  return [...views.values()].filter((view) => found.has(view));
}

const messageOf = (error: unknown): string =>
  error instanceof Error ? error.message : String(error);

export class Engine {
  private readonly answers = new Map<string, Answered | Refused>();

  private constructor(private readonly airlayer: Airlayer) {}

  static async start(): Promise<Engine> {
    const airlayer = await loadTool<Airlayer>(AIRLAYER);
    airlayer.initSync({ module: readFileSync(toolFile(AIRLAYER, "airlayer_bg.wasm")) });
    return new Engine(airlayer);
  }

  /** What the platform refuses these views and topics as a whole for, in the engine's words. */
  complaints(views: Iterable<{ text: string }>, topics: Iterable<{ text: string }> = []): string[] {
    const textsOf = (files: Iterable<{ text: string }>) => [...files].map(({ text }) => text);
    try {
      this.airlayer.validate(textsOf(views), textsOf(topics));
      return [];
    } catch (error) {
      return messageOf(error).split("\n");
    }
  }

  ask(model: DataModel, question: Question): Answered | Refused {
    const topic = putTo(model, question);
    if (!topic) return { refused: `Topic '${question.topic}' not found` };
    for (const { granularity } of question.times) {
      if (granularity === undefined || GRANULARITIES.has(granularity)) continue;
      return { refused: `there is no granularity \`${granularity}\`` };
    }
    const datasource = askedThrough(model, topic)?.datasource;
    if (!datasource) return { refused: `No datasource found for topic '${topic.name}'` };
    const [first] = model.databases.values();
    const asked = model.databases.get(datasource);
    const { dialect } = asked ?? first ?? { dialect: "duckdb" };
    const query = queryOf(question, topic);
    const other = namedIn(query, model).find(({ datasource: name = "" }) => {
      const own = model.databases.get(name);
      // Two names can stand for one database.
      return own && asked && (own.dialect !== asked.dialect || own.settings !== asked.settings);
    });
    if (other) {
      const own = `\`${other.name}\` is in the database \`${other.datasource}\``;
      return { refused: `${own}, and all of a topic is asked in one, here \`${datasource}\`` };
    }
    const views = viewsFor(query, model).map(({ text }) => text);
    return this.compile(views, JSON.stringify(query), dialect);
  }

  private compile(views: string[], query: string, dialect: string): Answered | Refused {
    const key = [dialect, query, ...views].join("\0");
    const known = this.answers.get(key) ?? this.compiled(views, query, dialect);
    this.answers.set(key, known);
    return known;
  }

  private compiled(views: string[], query: string, dialect: string): Answered | Refused {
    try {
      const { sql } = this.airlayer.compile(views, query, dialect, []) as { sql: string };
      return { sql, dialect };
    } catch (error) {
      return { refused: messageOf(error).replace(/^Query error: /, "") };
    }
  }
}
