/**
 * Columns that are not there yet, and those that will be gone. A view and the
 * SQL that fills its table are shipped together, but the table changes only
 * when that SQL has run: until then the warehouse refuses the fields that are
 * made of a new column, and from then on those made of one that is left out.
 * With them goes every question to a view that names it in SQL of its own.
 */

import { type Made, type Piece, under } from "../sql/made.js";
import type { View } from "./data-model.js";
import type { Definitions } from "./definitions.js";

/** What a field, and the SQL of its view, say themselves. */
function saidOf(name: string, definitions: Definitions): Made[] {
  const view = definitions.model.views.get(name.split(".")[0] ?? "");
  // A view that only names its table is asked for the fields of a question, and no more.
  const all = [...definitions.named(name), ...(view?.sql ? definitions.viewOf(view).all() : [])];
  // What a table itself is filled from does not matter to those who read it.
  return [...under(all, ({ piece }) => !piece?.text.path.endsWith(".sql"))];
}

/** The columns that these take from tables, each as `[table, column]`. Of a UNION each SELECT has a number. */
const takenBy = (said: readonly Made[]): string[][] =>
  said.flatMap(({ from }) =>
    from.flatMap(({ piece }) =>
      piece ? [[piece.slot.split(/[[ ]/, 1)[0] ?? "", piece.about]] : []
    )
  );

/** Whether a field, or the SQL of its view, takes a column that the tables of `live` do not have. */
export const isAhead = (name: string, now: Definitions, live: Definitions): boolean =>
  takenBy(saidOf(name, now)).some(
    ([table = "", column = ""]) =>
      now.tableOf(table).names?.has(column) && lacks(live, table, column)
  );

export interface Lost {
  column: string;
  /** The SQL that leaves it out; absent when the table never had it. */
  path?: string;
  /** Where it is named. */
  at: { path: string; line: number };
}

/** The SQL that makes a table anew, without a column that it has in the live version. */
function withoutIt(table: string, column: string, now: Definitions, live: Definitions) {
  const had = live.tableOf(table).names?.has(column);
  const has = now.tableOf(table).names?.has(column);
  const [build] = now.builds.get(table) ?? [];
  // One that only adds rows to a table leaves its columns as they are.
  return had && has === false && build?.isWhole ? build.path : undefined;
}

/** The names in a field, and in the SQL of its view, that no table around them has. */
const missingIn = (said: readonly Made[]): Map<string, Piece> =>
  new Map(
    said.flatMap(({ piece }) => piece?.missing?.().map((name) => [name, piece] as const) ?? [])
  );

/** The first column that a field, or the SQL of its view, names and its table does not have, or not for long. */
export function lostBy(name: string, now: Definitions, live: Definitions): Lost | undefined {
  const missing = missingIn(saidOf(name, now));
  if (missing.size === 0) return undefined;
  const before = saidOf(name, live);
  const already = missingIn(before);
  const [lost] = [...missing].filter(([column]) => !already.has(column));
  if (!lost) return undefined;
  const [column, { text, tokens }] = lost;
  const paths = takenBy(before).map(([table = ""]) => withoutIt(table, column, now, live));
  const at = { path: text.path, line: text.lineAt(tokens[0]?.start ?? 0) };
  return { column, path: paths.find((path) => path !== undefined), at };
}

function lacks({ builds, tableOf, model }: Definitions, table: string, column: string): boolean {
  if (builds.has(table)) return tableOf(table).names?.has(column) === false;
  // One that somebody else fills is there already, and nobody here knows its columns.
  const isRead = ({ sql, table: own = "" }: View): boolean =>
    (sql ?? own).toLowerCase().includes(table);
  return ![...model.views.values()].some(isRead);
}
