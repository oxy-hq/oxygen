/**
 * Which tables a SQL text reads, which columns each of them must have, and
 * what the text says of those.
 *
 * A column written as `o.total` belongs to the table behind `o`, also through
 * a `WITH` part. One written alone belongs to the only table there is; among
 * several it is `loose`, and whoever makes the tables decides.
 */

import {
  addUses,
  countUses,
  newUses,
  type Uses,
  type UsesByColumn,
  usesAt
} from "./column-uses.js";
import { fullName, resultsOf, Scopes, selectOf, type TableColumnName } from "./sql-scopes.js";
import { type SqlNode, walk, walkOne } from "./sql-tree.js";

/** One place in the text where a table is named. */
interface TablePlace {
  table: string;
  /** Where its name starts, in bytes. */
  at: number;
  alias: string;
}

export interface SqlReads {
  /** `schema.table` → the columns read from it, and how each is used. */
  tables: Map<string, UsesByColumn>;
  loose: UsesByColumn;
  places: TablePlace[];
  /** Columns of two tables that a join holds against each other. */
  same: Array<[TableColumnName, TableColumnName]>;
}

/** Collects what the SELECTs of a text read. */
class Reader {
  readonly reads: SqlReads = { tables: new Map(), loose: new Map(), places: [], same: [] };

  constructor(private readonly scopes: Scopes) {}

  table(name: string): UsesByColumn {
    const known = this.reads.tables.get(name) ?? new Map<string, Uses>();
    this.reads.tables.set(name, known);
    return known;
  }

  /** `a.x = b.y` and `a.x IN (SELECT y …)`: two columns that hold the key of one thing. */
  private compared(node: SqlNode, select: SqlNode): void {
    const inside = node.class === "SUBQUERY" && node.child ? selectOf(node.subquery) : undefined;
    const right = inside
      ? this.scopes.originOf(resultsOf(inside)[0], inside)
      : node.type === "COMPARE_EQUAL" && this.scopes.originOf(node.right, select);
    const left = right && this.scopes.originOf(node.left ?? node.child, select);
    if (left && right && left.table !== right.table) this.reads.same.push([left, right]);
  }

  /** Takes in the columns of one part of `select`; the names in `given` are its results, not columns. */
  private read(part: unknown, given: ReadonlySet<string>, select: SqlNode): void {
    const usesOf = (names: string[]): Uses => {
      const isResult = names.length === 1 && given.has((names[0] as string).toLowerCase());
      const found = isResult ? undefined : this.scopes.origin(names, select);
      if (!found) return newUses();
      return usesAt(found.table ? this.table(found.table) : this.reads.loose, found.column);
    };
    countUses(part, usesOf, walkOne);
    walkOne(part, (node) => {
      this.compared(node, select);
      const using = node.type === "JOIN" ? (node.using_columns as string[]) : [];
      for (const table of this.scopes.tablesOf(select)) {
        for (const name of using) usesAt(this.table(table), name);
      }
    });
  }

  select(select: SqlNode): void {
    const results = resultsOf(select);
    const given = new Set(results.flatMap(({ alias }) => alias?.toLowerCase() || []));
    for (const [key, part] of Object.entries(select)) {
      if (key !== "cte_map" && key !== "select_list") this.read(part, given, select);
    }
    for (const one of results) {
      // What stands behind a name may read a column that is called the same.
      const others = new Set([...given].filter((name) => name !== one.alias?.toLowerCase()));
      this.read(one, others, select);
    }
  }
}

export function readsOf(statements: SqlNode[]): SqlReads {
  const scopes = new Scopes(statements);
  const reader = new Reader(scopes);
  walk(statements, (node) => {
    if (node.type === "SELECT_NODE") reader.select(node);
    if (node.type !== "BASE_TABLE" || scopes.isPart(node)) return;
    const table = fullName(node);
    // Whoever only counts its rows names no column of it.
    reader.table(table);
    const at = Number(node.query_location);
    reader.reads.places.push({ table, at, alias: String(node.alias ?? "") });
  });
  return reader.reads;
}

function together(all: Iterable<UsesByColumn>): UsesByColumn {
  const both: UsesByColumn = new Map();
  for (const one of all) for (const [name, uses] of one) addUses(usesAt(both, name), uses);
  return both;
}

/**
 * What the text says of the columns of `table`. Two tables may keep their days
 * under one name, the one as a date and the other as a number such as
 * 20261225. So its own uses count; where they say nothing of a name, all uses
 * of that name do.
 */
export function usesIn({ tables, loose }: SqlReads, table: string): UsesByColumn {
  const all = together([loose, ...tables.values()]);
  for (const [name, uses] of together([loose, tables.get(table) ?? new Map()])) {
    if (uses.votes.size) all.set(name, uses);
  }
  return all;
}

const BARE = /^(?:"[^"]*"|[\w$]+)(?:\s*\.\s*(?:"[^"]*"|[\w$]+))*/;

/** The text with each table's name replaced by what `nameOf` calls it. */
export function withTables(
  sql: string,
  places: TablePlace[],
  nameOf: (table: string) => string
): string {
  let bytes = Buffer.from(sql);
  for (const { table, at, alias } of [...places].sort((a, b) => b.at - a.at)) {
    const rest = bytes.subarray(at).toString();
    const written = rest.match(BARE)?.[0] ?? "";
    // Columns written `orders.total` still find it under its own name.
    const own = alias ? "" : ` AS "${table.split(".").at(-1)}"`;
    bytes = Buffer.concat([
      bytes.subarray(0, at),
      Buffer.from(`${nameOf(table)}${own}${rest.slice(written.length)}`)
    ]);
  }
  return bytes.toString();
}
