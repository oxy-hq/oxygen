/**
 * Questions to the data model, answered the way the platform does: the same
 * engine turns a question into SQL over the whole model, and the made-up
 * tables stand where the real ones would. What the platform refuses is
 * refused here, in its words.
 */

import { readFileSync } from "node:fs";
import { messageOf, type Rows } from "../local-app/answers.js";
import { AIRLAYER, loadTool, toolFile } from "../local-app/tools.js";
import { isWord, sqlTokens } from "../model-check/sql/tokens.js";
import type { DataModel, Filter, Topic, View } from "./data-model.js";
import type { Database } from "./database.js";
import { Refused } from "./refused.js";
import type { Tables } from "./tables.js";

type Engine = typeof import("airlayer");

interface Sorted {
  field: string;
  direction?: string;
}

/** What a page sends. */
export interface Question {
  topic?: string;
  dimensions?: string[];
  measures?: string[];
  filters?: Filter[];
  time_dimensions?: Array<{ dimension: string; granularity?: string }>;
  orders?: Sorted[];
  order?: Sorted[];
  limit?: number;
  offset?: number;
}

interface Compiled {
  sql: string;
  params: string[];
}

/** The most rows the platform sends; one more is read to know whether there were more. */
const MOST_ROWS = 10_000;

/** What the engine calls an operator, where it is another word than a page's. */
const OPERATORS: Record<string, string> = {
  eq: "equals",
  neq: "notEquals",
  in: "equals",
  not_in: "notEquals",
  in_date_range: "inDateRange",
  not_in_date_range: "notInDateRange"
};

let loaded: Promise<Engine> | undefined;

/** The engine, started once. */
function loadEngine(): Promise<Engine> {
  loaded ??= (async () => {
    const engine = await loadTool<Engine>(AIRLAYER);
    engine.initSync({ module: readFileSync(toolFile(AIRLAYER, "airlayer_bg.wasm")) });
    return engine;
  })();
  return loaded;
}

/** A view as the engine reads it, over the made-up table called `table`. */
function viewText({ written, name }: View, table: string): string {
  const measures = Array.isArray(written.measures) ? written.measures : [];
  return JSON.stringify({
    name,
    description: name,
    datasource: "made_up",
    dialect: "duckdb",
    table: `made_up.${table}`,
    entities: written.entities,
    dimensions: written.dimensions,
    // The platform adds this one to every view.
    measures: [...measures, { name: "__oxy_row_count", type: "count" }]
  });
}

/** A field without a view is the topic's own. */
function inTopic(field: string | undefined, topic: string): string {
  if (!field) throw new Refused("invalid request body: missing field `field`");
  return field.includes(".") ? field : `${topic}.${field}`;
}

function valuesOf({ op = "eq", value, values, from, to, field }: Filter): string[] {
  const all = /date_range$/.test(op) ? [from, to] : (values ?? [value]);
  if (all.some((one) => one === null || one === undefined)) {
    throw new Refused(`runtime error: NULL filter value for '${field}'`, "semantic_compile_failed");
  }
  return all.map(String);
}

/** The engine's own form of a question to `topic`. */
function queryOf(question: Question, topic: Topic): Record<string, unknown> {
  const at = (field: string): string => inTopic(field, topic.name);
  return {
    dimensions: question.dimensions ?? [],
    measures: question.measures ?? [],
    filters: [...topic.filters, ...(question.filters ?? [])].map((filter) => ({
      member: at(filter.field),
      operator: OPERATORS[filter.op ?? "eq"] ?? filter.op,
      values: valuesOf(filter)
    })),
    time_dimensions: (question.time_dimensions ?? []).map(({ dimension, granularity }) => ({
      dimension: at(dimension),
      granularity
    })),
    order: (question.orders ?? question.order ?? []).map(({ field, direction }) => ({
      id: at(field),
      desc: String(direction).toLowerCase() === "desc"
    })),
    limit: Math.min(question.limit ?? MOST_ROWS + 1, MOST_ROWS + 1),
    offset: question.offset,
    through: topic.baseView ? [topic.baseView] : undefined
  };
}

/**
 * The engine calls a column `items__on_hand`; the platform sends a page
 * `on_hand`, as long as no other column would then have the same name. A date
 * by month keeps its long name: `sales__sold_on__month`.
 */
export function sentNames(columns: string[]): string[] {
  const members = columns.map((column) => {
    const [, member, ...others] = column.split("__");
    return member && !others.length ? member : column;
  });
  return columns.map((column, at) => {
    const member = members[at] as string;
    return members.indexOf(member) === members.lastIndexOf(member) ? member : column;
  });
}

/**
 * Airhouse holds the questions of an app to stricter rules than the ones a
 * view's author works under. This is the one that views have run into, and
 * `model-check/model/faults.ts` knows it too.
 */
function refuseToReaders({ name, sql = "", database = "" }: View): void {
  const tokens = /^airhouse/.test(database) ? sqlTokens(sql) : [];
  const isRefused = tokens.some(
    (token, at) => isWord(token, "as") && isWord(tokens[at + 1], "materialized")
  );
  if (!isRefused) return;
  const why = "the warehouse refuses `AS MATERIALIZED` to people who use an app";
  throw new Refused(`runtime error: view '${name}': ${why}`);
}

export class Questions {
  /** The views, each as the engine reads it. */
  private readonly texts: string[];

  constructor(
    private readonly model: DataModel,
    private readonly tables: Tables,
    private readonly database: Database
  ) {
    this.texts = [...model.views.values()].map((view) => viewText(view, tables.ofView(view).id));
  }

  /** The topic a question names; refused when it asks for nothing, or of no topic there is. */
  private topicOf({ topic, ...question }: Question): Topic {
    if (!topic) throw new Refused("`topic` is required", "semantic_topic_missing");
    const { dimensions = [], measures = [], time_dimensions: times = [] } = question;
    if (!dimensions.length && !measures.length && !times.length) {
      throw new Refused(
        "at least one of dimensions, measures, or time_dimensions must be non-empty",
        "semantic_selection_empty"
      );
    }
    const found = this.model.topics.get(topic);
    if (found) return found;
    const known = [...this.model.topics.keys()].map((name) => JSON.stringify(name)).join(", ");
    throw new Refused(
      `validation error: Topic '${topic}' not found. Available: [${known}]`,
      "semantic_compile_failed"
    );
  }

  private async compile(question: Question, topic: Topic): Promise<Compiled> {
    const engine = await loadEngine();
    try {
      const query = JSON.stringify(queryOf(question, topic));
      return engine.compile(this.texts, query, "duckdb", []) as Compiled;
    } catch (error) {
      if (error instanceof Refused) throw error;
      throw new Refused(
        `runtime error: query compilation error: ${messageOf(error)}`,
        "semantic_compile_failed"
      );
    }
  }

  /** Makes the tables a compiled question reads. */
  private async prepare(sql: string): Promise<void> {
    const ids = new Set([...sql.matchAll(/made_up\.(\w+)/g)].map(([, id]) => id));
    const read = this.tables.all().filter(({ id }) => ids.has(id));
    for (const { view } of read) if (view) refuseToReaders(view);
    for (const table of read) await this.tables.ready(table);
  }

  async answer(question: Question): Promise<Rows> {
    const topic = this.topicOf(question);
    const { sql, params } = await this.compile(question, topic);
    await this.prepare(sql);
    const { views } = this.model;
    const isClickHouse = topic.views.some((name) => views.get(name)?.database === "clickhouse");
    const { columns, rows } = await this.database.read(sql, params, isClickHouse);
    return { columns, rows: rows.slice(0, MOST_ROWS), truncated: rows.length > MOST_ROWS };
  }
}
