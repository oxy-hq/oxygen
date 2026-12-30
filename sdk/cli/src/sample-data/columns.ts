/**
 * The columns of each table the data model reads: what each one holds, in the
 * model's own words.
 *
 * A view names its columns inside expressions, so every expression is parsed
 * and what it does with a column is read off (`column-uses.ts`). What the
 * model says outright, a dimension's type, samples and description, goes
 * before any guess.
 */

import {
  addUses,
  type ColumnKind,
  kindByName,
  mostVoted,
  newUses,
  readUses,
  type Uses,
  vote
} from "./column-uses.js";
import type { DataModel, Dimension, Measure, View } from "./data-model.js";
import type { Database } from "./database.js";
import { spanOf } from "./measures.js";
import { namesOf, type SqlNode, uncast, walk } from "./sql-tree.js";

export interface Column extends Uses {
  name: string;
  kind: ColumnKind;
  /** What the model says it is. */
  says: string;
  samples: string[];
  /** The days its measures say they cover: `units_180d` over a column called `units_recent`. */
  covers: Set<number>;
  /** The model gives its kind outright, not only by how it is used. */
  declared: boolean;
  /** It holds nothing but its words: the table checks it. */
  closed?: boolean;
  /** Every row must hold something: the table forbids an empty cell. */
  required?: boolean;
}

export type Columns = Map<string, Column>;

const DECLARED: Record<string, ColumnKind> = {
  string: "text",
  number: "number",
  boolean: "boolean",
  date: "date",
  datetime: "datetime"
};

export const newColumn = (name: string, kind: ColumnKind = "text"): Column => ({
  ...newUses(),
  name,
  kind,
  says: "",
  samples: [],
  covers: new Set(),
  declared: false
});

/** The columns an expression reads, by their last name. */
export function columnsRead(expression: SqlNode): string[] {
  const names = new Set<string>();
  walk(expression, (node) => {
    const name = namesOf(node).at(-1);
    if (name) names.add(name);
  });
  return [...names];
}

/** An expression names another member as `{{ member }}` or `{{ view.member }}`. */
const REFERENCE = /\{\{\s*([\w.]+)\s*\}\}/g;

/** An expression with the view's own members written out. Another view's member is a 1. */
function writtenOut(expr: string, view: View, depth = 0): string {
  return expr.replace(REFERENCE, (_, reference: string) => {
    const member = reference.split(".").at(-1);
    const found = view.dimensions.find(({ name }) => name === member);
    return found && depth < 8 ? `(${writtenOut(found.expr, view, depth + 1)})` : "1";
  });
}

type Tree = SqlNode | undefined;

/** Parses all expressions in one go, and one by one only when one of them cannot be read. */
async function parseAll(expressions: string[], database: Database): Promise<Tree[]> {
  const parsed = async (some: string[]): Promise<SqlNode[]> => {
    const sql = `SELECT ${some.map((one) => `(${one}\n)`).join(", ")}`;
    const [select] = (await database.parse(sql)).statements ?? [];
    return ((select?.node as SqlNode | undefined)?.select_list ?? []) as SqlNode[];
  };
  const together = expressions.length ? await parsed(expressions) : [];
  if (together.length === expressions.length) return together;
  const alone: Tree[] = [];
  for (const one of expressions) alone.push((await parsed([one]))[0]);
  return alone;
}

/** What the model says about the columns of one view, while it is being read. */
class ColumnReader {
  readonly columns: Columns = new Map();
  /** Dimension → the columns its expression reads. */
  readonly behind = new Map<string, string[]>();

  private at(name: string): Column {
    const known = this.columns.get(name);
    if (known) return known;
    const made = newColumn(name);
    this.columns.set(name, made);
    return made;
  }

  /** Counts the uses in `tree` and gives back the columns it names. */
  read(tree: Tree): string[] {
    const uses = readUses(tree);
    for (const [name, one] of uses) addUses(this.at(name), one);
    return [...uses.keys()];
  }

  dimension(dimension: Dimension, tree: Tree): void {
    const names = this.read(tree);
    this.behind.set(dimension.name, names);
    const [only] = names;
    if (!only || names.length > 1) return;
    const column = this.at(only);
    const declared = DECLARED[dimension.type];
    if (uncast(tree)?.class === "COLUMN_REF") column.says ||= dimension.description;
    if (tree?.class === "COLUMN_REF") {
      column.declared = declared !== undefined;
      column.kind = declared ?? column.kind;
      column.samples.push(...dimension.samples);
    } else if (declared === "date" || declared === "datetime") vote(column, "date", 2);
  }

  measure(measure: Measure, tree: Tree): void {
    const names = this.read(tree);
    const [only] = names;
    if (!only || names.length > 1) return;
    const column = this.at(only);
    const { days } = spanOf(measure.name);
    if (days && tree?.class === "COLUMN_REF" && !measure.filters.length) column.covers.add(days);
    if (/^(sum|average|median)$/.test(measure.type)) vote(column, "number", 2);
    column.says ||= measure.description;
  }

  settle(): Columns {
    for (const column of this.columns.values()) {
      if (!column.declared) column.kind = mostVoted(column) ?? kindByName(column.name);
    }
    return this.columns;
  }
}

export interface ViewColumns {
  columns: Columns;
  behind: Map<string, string[]>;
}

export async function columnsOf(view: View, database: Database): Promise<ViewColumns> {
  const reader = new ColumnReader();
  const parts = [
    ...view.dimensions.map((dimension) => ({
      expr: dimension.expr,
      read: (tree: Tree): unknown => reader.dimension(dimension, tree)
    })),
    ...view.measures.map((measure) => ({
      expr: measure.expr,
      read: (tree: Tree): unknown => reader.measure(measure, tree)
    })),
    ...view.measures.flatMap(({ filters }) =>
      filters.map((expr) => ({ expr, read: (tree: Tree): unknown => reader.read(tree) }))
    )
  ].flatMap(({ expr, read }) => (expr === undefined ? [] : [{ expr, read }]));
  const trees = await parseAll(
    parts.map(({ expr }) => writtenOut(expr, view)),
    database
  );
  for (const [i, { read }] of parts.entries()) read(trees[i]);
  return { columns: reader.settle(), behind: reader.behind };
}

/** The columns of every view, by the view's name. */
export async function modelColumns(
  model: DataModel,
  database: Database
): Promise<Map<string, ViewColumns>> {
  const all = new Map<string, ViewColumns>();
  for (const view of model.views.values()) all.set(view.name, await columnsOf(view, database));
  return all;
}
