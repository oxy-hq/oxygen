/** What one SQL text needs of the tables it reads: which columns, of which kind, with which words. */

import { isWritten, mostVoted, type UsesByColumn } from "./column-uses.js";
import type { Column, Columns } from "./columns.js";
import { columnFrom, type Declared } from "./sql-columns.js";
import type { SqlReads } from "./sql-reads.js";
import type { Table } from "./table-list.js";
import type { Tables } from "./tables.js";
import { isCode } from "./words.js";

/** The columns a text reads of each table, by the table's name. */
export type Needs = Map<string, Set<string>>;

/** How many words of a column's name are in the table's: `order_total` is rather in `orders`. */
const likeness = (table: string, column: string): number =>
  column
    .toLowerCase()
    .split("_")
    .filter((word) => word.length > 2 && table.toLowerCase().includes(word)).length;

const likeliest = (needs: Needs, column: string): string[] =>
  [...needs.keys()].sort((a, b) => likeness(b, column) - likeness(a, column));

/** The columns a text reads. One that no name ties to a table goes where it fits best. */
export function needsOf(reads: SqlReads, tables: Tables): Needs {
  const needs: Needs = new Map([...reads.tables].map(([name, all]) => [name, new Set(all.keys())]));
  for (const column of reads.loose.keys()) {
    const holds = [...needs].some(
      ([name, columns]) => columns.has(column) || tables.find(name)?.columns.has(column)
    );
    const [best] = holds ? [] : likeliest(needs, column);
    if (best) needs.get(best)?.add(column);
  }
  return needs;
}

/** Any other kind can only be told from what is done with a column, and this one by its name. */
const isGuess = ({ declared, kind }: Column): boolean => !declared && kind === "text";

/** The words of a column of which no file and no data model says all, with those that `asked` looks for. */
function wordsWith(known: Column, asked: ReadonlySet<string>): Set<string> | undefined {
  const { declared, closed, kind, words } = known;
  if (declared || closed || kind !== "text" || isCode(known)) return undefined;
  const all = new Set([...words, ...asked]);
  return all.size > words.size ? all : undefined;
}

/**
 * What the text needs of a table that is not in it, or is there as another
 * kind: a day that is held against 20261225 is that number here.
 */
export function extraFor(
  table: Table,
  columns: Set<string>,
  uses: UsesByColumn,
  declared: Declared
): Columns {
  const byName = new Map([...table.columns.values()].map((one) => [one.name.toLowerCase(), one]));
  const extra: Columns = new Map();
  for (const name of [...columns].sort()) {
    const known = byName.get(name.toLowerCase());
    const shown = uses.get(name);
    if (!known) extra.set(name, columnFrom(name, shown, declared));
    const kind = known && shown && mostVoted(shown);
    if (kind && kind !== known.kind && (isWritten(kind) || isGuess(known))) {
      extra.set(known.name, { ...known, kind });
    } else if (known && shown) {
      const words = wordsWith(known, shown.words);
      if (words) extra.set(known.name, { ...known, words });
    }
  }
  return extra;
}
