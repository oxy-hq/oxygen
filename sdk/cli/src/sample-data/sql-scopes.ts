/** What the names in a SQL text stand for: a table, or a part of the text that reads tables itself. */

import { namesOf, type SqlNode, uncast, walk } from "./sql-tree.js";

export interface TableColumnName {
  table: string;
  column: string;
}

/** A table by its name, without the database it is in. */
export const fullName = (node: SqlNode): string =>
  [node.schema_name, node.table_name].filter(Boolean).join(".");

/** A part a query names, `WITH part AS (…)`, or one it reads from in brackets. */
type Part = SqlNode | undefined;

/** The SELECT of a part. A UNION has the names of its first one. */
export function selectOf(part: unknown): Part {
  const { query, node = query?.node } = (part ?? {}) as {
    node?: SqlNode;
    query?: { node: SqlNode };
  };
  let select = node;
  while (select?.type === "SET_OPERATION_NODE") select = select.left as Part;
  return select;
}

/** A name is followed through so many parts, each reading the one before it. */
const MOST_PARTS = 6;

export const resultsOf = (part: Part): SqlNode[] => (part?.select_list ?? []) as SqlNode[];

/** The expression whose result `part` calls so. */
const givenBy = (part: Part, name: string): SqlNode | undefined =>
  resultsOf(part).find(
    (one) => (one.alias || namesOf(one).at(-1) || "").toLowerCase() === name.toLowerCase()
  );

/** Every `WITH` part of the statements, by its name in lower case. */
function partsOf(statements: SqlNode[]): Map<string, Part> {
  const parts = new Map<string, Part>();
  walk(statements, (node) => {
    const named = (node.cte_map as { map?: Array<{ key: string; value: unknown }> } | undefined)
      ?.map;
    for (const { key, value } of named ?? []) parts.set(key.toLowerCase(), selectOf(value));
  });
  return parts;
}

/** What one name in a FROM stands for. */
interface Source {
  table?: string;
  part?: Part;
}

/** The names a SELECT reads from, in lower case. */
type Scope = Map<string, Source>;

/** Finds the table behind a name, whichever SELECT of the text it is written in. */
export class Scopes {
  private readonly parts: Map<string, Part>;
  private readonly known = new Map<SqlNode, Scope>();

  constructor(statements: SqlNode[]) {
    this.parts = partsOf(statements);
  }

  /** Does this name in a FROM stand for a `WITH` part rather than for a table? */
  isPart({ schema_name: schema, table_name: name }: SqlNode): boolean {
    return !schema && this.parts.has(String(name).toLowerCase());
  }

  private addFrom(from: SqlNode | undefined, scope: Scope): void {
    if (!from || typeof from !== "object") return;
    const alias = String(from.alias ?? "");
    if (from.type === "BASE_TABLE") {
      const bare = String(from.table_name).toLowerCase();
      const source = this.isPart(from) ? { part: this.parts.get(bare) } : { table: fullName(from) };
      scope.set(alias.toLowerCase() || bare, source);
    } else if (from.type === "SUBQUERY" || from.type === "TABLE_FUNCTION") {
      const name = (alias || `part ${scope.size}`).toLowerCase();
      scope.set(name, { part: selectOf(from.subquery) });
    }
    for (const side of ["left", "right"]) this.addFrom(from[side] as SqlNode, scope);
  }

  private of(select: SqlNode): Scope {
    const known = this.known.get(select);
    if (known) return known;
    const scope: Scope = new Map();
    this.known.set(select, scope);
    this.addFrom(select.from_table as SqlNode, scope);
    return scope;
  }

  /** The tables `select` reads itself. */
  tablesOf(select: SqlNode): string[] {
    return [...this.of(select).values()].flatMap(({ table }) => table ?? []);
  }

  /** The part or the table a column of `select` is read from, where that is plain. */
  private sourceOf(names: string[], select: SqlNode): Source | undefined {
    const scope = this.of(select);
    if (names.length > 1) return scope.get((names.at(-2) as string).toLowerCase());
    const all = [...scope.values()];
    if (all.length < 2) return all[0];
    return all.find(({ part }) => givenBy(part, names[0] as string));
  }

  /**
   * The column behind one of `select`, also through the parts it reads, and its table where that is
   * plain. `undefined` for what a part works out itself.
   */
  origin(
    names: string[],
    select: Part,
    depth = 0
  ): (Partial<TableColumnName> & { column: string }) | undefined {
    const column = names.at(-1) as string;
    const source = select && depth < MOST_PARTS ? this.sourceOf(names, select) : undefined;
    const given = source?.part && givenBy(source.part, column);
    if (!given) {
      // A part hands on what it does not name with a `*`, or with the `p.*` of one table.
      const [star, another] = resultsOf(source?.part).filter(({ type }) => type === "STAR");
      if (!star || another) return { table: source?.table, column };
      const behind = [star.relation_name as string, column].filter(Boolean);
      return this.origin(behind, source?.part, depth + 1);
    }
    const inside = namesOf(uncast(given) as SqlNode);
    return inside.length ? this.origin(inside, source?.part, depth + 1) : undefined;
  }

  /** The table and column an expression of `select` is, also behind a cast. */
  originOf(expression: unknown, select: Part): TableColumnName | undefined {
    const names = namesOf((uncast(expression as SqlNode) ?? {}) as SqlNode);
    const { table, column = "" } = (names.length && this.origin(names, select)) || {};
    return table ? { table, column } : undefined;
  }
}
