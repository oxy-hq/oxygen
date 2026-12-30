/**
 * What a view's own SQL says about its columns: which ones a key is joined
 * from, the words a CASE gives, and what it calls the columns of its sources.
 */

import { fromClickHouse, withNamesQuoted } from "./clickhouse-words.js";
import { columnsRead } from "./columns.js";
import type { DataModel } from "./data-model.js";
import type { Database } from "./database.js";
import {
  columnOf,
  constantOf,
  functionOf,
  namesOf,
  type SqlNode,
  uncast,
  walk
} from "./sql-tree.js";

export interface ViewSql {
  /** Column → the columns whose values it joins into one text: `sku || '|' || day`. */
  joined: Map<string, string[]>;
  /** Column → the words a CASE, or the parts of a UNION, give it. */
  words: Map<string, string[]>;
  /** Column of a table it reads → what the view calls it, once for each time it does. */
  calls: Array<[column: string, called: string]>;
}

const isJoinedText = (node: SqlNode): boolean =>
  /^(\|\||concat|concat_ws)$/.test(functionOf(uncast(node)));

/** Column → the other columns of the SELECT that its text is joined from. */
function joinedIn(select: SqlNode | undefined): Map<string, string[]> {
  const list = (select?.select_list ?? []) as SqlNode[];
  const given = new Map(list.map((one) => [one.alias || namesOf(one).at(-1) || "", one]));
  /** What a column is called where it comes from → what the SELECT calls it. */
  const called = new Map<string, string>();
  for (const [name, expression] of given) {
    const [only, ...others] = columnsRead(expression);
    if (only && !others.length && !called.has(only)) called.set(only, name);
  }
  const joined = new Map<string, string[]>();
  for (const [name, expression] of given) {
    if (!isJoinedText(expression)) continue;
    const parts = columnsRead(expression).map((one) => (given.has(one) ? one : called.get(one)));
    const found = parts.filter((one): one is string => one !== undefined && one !== name);
    if (found.length > 1) joined.set(name, [...new Set(found)]);
  }
  return joined;
}

/** The words a CASE may give. A CASE that also gives something else than words has no list. */
function wordsOfCase(expression: SqlNode | undefined): string[] {
  const bare = uncast(expression);
  if (bare?.class !== "CASE") return [];
  const given = [
    ...((bare.case_checks ?? []) as SqlNode[]).map((check) => check.then_expr as SqlNode),
    bare.else_expr as SqlNode
  ];
  const isNull = (node: SqlNode | undefined): boolean =>
    !node || (uncast(node)?.class === "CONSTANT" && constantOf(node) === undefined);
  const words = given.map(constantOf).filter((word) => typeof word === "string");
  return given.every((one) => typeof constantOf(one) === "string" || isNull(one)) ? words : [];
}

/** `itemid AS item_number`, in any SELECT of the statement: what the model calls a column of its source. */
function callsIn(node: SqlNode): Array<[string, string]> {
  const calls: Array<[string, string]> = [];
  walk(node, (one) => {
    for (const given of (one.select_list ?? []) as SqlNode[]) {
      const column = columnOf(given)?.at(-1)?.toLowerCase();
      const called = given.alias?.toLowerCase();
      if (column && called && called !== column) calls.push([column, called]);
    }
  });
  return calls;
}

const wordOf = (expression: SqlNode): string[] => {
  const constant = constantOf(expression);
  return typeof constant === "string" ? [constant] : [];
};

/** Column → the words `given` finds, wherever in the statement something is called so. */
function gathered(node: SqlNode, given: typeof wordOf): Map<string, string[]> {
  const words = new Map<string, string[]>();
  walk(node, (one) => {
    const own = one.alias ? given(one) : [];
    const known = words.get(one.alias as string) ?? [];
    if (own.length) words.set(one.alias as string, [...new Set([...known, ...own])]);
  });
  return words;
}

/**
 * Column → its words, also by the names it gets later. Where a CASE gives
 * them, a word that a part of a UNION has there instead is of another sort of
 * row: `'monthly_bill' AS basis` beside the bases of the items.
 */
function wordsIn(node: SqlNode, calls: ViewSql["calls"]): Map<string, string[]> {
  const words = new Map([...gathered(node, wordOf), ...gathered(node, wordsOfCase)]);
  for (const [column, called] of calls) {
    const own = words.get(column);
    if (own && !words.has(called)) words.set(called, own);
  }
  return words;
}

function readView(node: SqlNode): ViewSql {
  const calls = callsIn(node);
  const joined = joinedIn(node.type === "SELECT_NODE" ? node : undefined);
  return { joined, words: wordsIn(node, calls), calls };
}

/** What each view with SQL of its own says in it, by the view's name. */
export async function viewSqls(
  model: DataModel,
  database: Database
): Promise<Map<string, ViewSql>> {
  const all = new Map<string, ViewSql>();
  for (const { name, sql } of model.views.values()) {
    if (!sql) continue;
    for (const text of [sql, fromClickHouse(sql)]) {
      const node = (await database.parse(withNamesQuoted(text))).statements?.[0]?.node;
      if (!node) continue;
      all.set(name, readView(node as SqlNode));
      break;
    }
  }
  return all;
}
