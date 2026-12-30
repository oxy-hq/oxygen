/**
 * The SQL files of a workspace that fill tables. A view often reads a table
 * that a scheduled query of the same repository fills: what the view's numbers
 * are made of is then written there.
 */

import type { SourceFiles } from "../run/resolve.js";
import { namesAt, startsQuery } from "../sql/query.js";
import { isSign, isWord, reaches, type SqlToken, split, sqlTokens } from "../sql/tokens.js";

export interface Build {
  path: string;
  query: SqlToken[];
  /** What the columns of the query are called in the table, by their place: `INSERT INTO t (a, b)`. */
  into?: string[];
  /** It is a whole statement, which changes rows that are in the table already. */
  isChange?: true;
  /** It makes the table anew, with these columns and no others. */
  isWhole?: true;
}

/** A table by its schema and its name. The database in front is left out: not every text has it. */
export const tableKey = (name: string): string => name.toLowerCase().split(".").slice(-2).join(".");

const BEFORE_NAME = new Set(
  "create or replace temp temporary table view materialized if not exists insert into delete from update merge".split(
    " "
  )
);

/**
 * `CREATE TABLE name AS query`, `INSERT INTO name query`, or what changes rows in
 * a table: `DELETE FROM name WHERE …`. One that takes out all of them is there to
 * fill it anew.
 */
function filledBy(statement: SqlToken[]): (Omit<Build, "path"> & { table: string }) | undefined {
  const isChange = isWord(statement[0], "delete", "update", "merge");
  if (!isChange && !isWord(statement[0], "create", "insert")) return undefined;
  // What still has a `{{ … }}` to fill in is made into SQL first, and that is what runs.
  if (statement.some(({ kind }) => kind === "template")) return undefined;
  const at = statement.findIndex(({ kind, text }) => kind !== "word" || !BEFORE_NAME.has(text));
  let end = at + 1;
  while (isSign(statement[end], ".")) end += 2;
  const table = tableKey(
    statement
      .slice(at, end)
      .map(({ text }) => text)
      .join("")
  );
  if (isChange) {
    return end < statement.length ? { table, query: statement, isChange } : undefined;
  }
  const into = isWord(statement[0], "insert") ? namesAt(statement, end) : undefined;
  while (end < statement.length && !startsQuery(statement, end)) end = reaches(statement, end) + 1;
  if (end >= statement.length) return undefined;
  // `CREATE TABLE IF NOT EXISTS` leaves the one that is there.
  const isWhole =
    isWord(statement[0], "create") && !statement.slice(0, at).some((token) => isWord(token, "if"));
  return { table, query: statement.slice(end), into, ...(isWhole && { isWhole }) };
}

/** These leave the rows of every table as they are, or take out all of them for another one to fill it. */
const LEAVES_ROWS = new Set(
  "select from describe summarize show explain begin start commit rollback grant revoke comment drop truncate analyze vacuum checkpoint".split(
    " "
  )
);

/** Whether a statement can change what is in a table, now or by what it sets for those behind it. */
function changesRows(statement: SqlToken[]): boolean {
  const [first, second] = statement;
  if (first?.kind === "word" && LEAVES_ROWS.has(first.text)) return false;
  const says = (...words: string[]): boolean => statement.some((token) => isWord(token, ...words));
  if (isWord(first, "with")) return says("insert", "update", "delete", "merge");
  if (isWord(first, "delete")) return says("where", "using");
  // A table that is there stays as it is, whatever columns are named for a new one.
  const isOnlyNamed = !statement.some((_, at) => startsQuery(statement, at));
  return !isWord(first, "create") || !(isWord(second, "schema") || (says("if") && isOnlyNamed));
}

/** Whether all that a file does to the rows of tables is followed to the numbers behind. */
export const isFollowed = (sql: string): boolean =>
  split(sqlTokens(sql), ";").every((each) => filledBy(each) !== undefined || !changesRows(each));

/** By table, the queries that fill it. */
export type Builds = ReadonlyMap<string, Build[]>;

export function buildsIn(files: SourceFiles, paths: readonly string[]): Builds {
  const builds = new Map<string, Build[]>();
  for (const path of paths) {
    const sql = files.read(path) ?? "";
    if (!/\b(?:create|insert|delete|update|merge)\b/i.test(sql)) continue;
    const statements = split(sqlTokens(sql), ";").flatMap((each) => filledBy(each) ?? []);
    for (const { table, ...build } of statements) {
      builds.set(table, [...(builds.get(table) ?? []), { path, ...build }]);
    }
  }
  // Of a table that nobody here fills, not all that changes it is here either.
  for (const [table, own] of builds)
    if (own.every(({ isChange }) => isChange)) builds.delete(table);
  return builds;
}

/** SQL that puts rows into a table, or changes those that are in it. */
const FILLS =
  /\b(?:(?:insert|merge)\s+into|delete\s+from|update\s+(?:\{\{[^}]*\}\}|[\w."])+\s+set|create\s+(?:or\s+replace\s+)?(?:\w+\s+)?(?:table|view)\b[^;]*?\bas)\b/i;
const HAS_SQL = /\.sql$|\.(?:automation|procedure|workflow)\.ya?ml$/;
/** Airform makes a table of each of its models, and these are plain queries. */
const AIRFORM = /(?:^|\/)modeling\/.*\.sql$/;

/** Whether the SQL in a file fills a table, in whatever way: an automation can have SQL of its own. */
export const fillsTables = (path: string, text: string): boolean =>
  AIRFORM.test(path) || (HAS_SQL.test(path) && FILLS.test(text.replace(/^\s*(?:#|--).*$/gm, "")));

/** Every name in a query that a table could have. */
export const namesIn = (query: readonly SqlToken[]): string[] =>
  query.map(({ text }, at) =>
    isSign(query[at + 1], ".") ? tableKey(`${text}.${query[at + 2]?.text}`) : text
  );

/**
 * The files that have to run before some files show what is written anew: of
 * those written anew and all that read their tables, the ones that are asked
 * for, each behind those that fill what it reads.
 */
export function toRun(
  builds: Builds,
  isAnew: (path: string) => boolean,
  isAsked: (path: string) => boolean
): string[] {
  const all = [...builds].flatMap(([table, own]) =>
    own.map(({ path, query }) => ({ table, path, names: new Set(namesIn(query)) }))
  );
  // A set takes new items while it is gone through.
  const again = new Set(all.filter(({ path }) => isAnew(path)));
  for (const { table } of again) {
    for (const each of all) if (each.names.has(table)) again.add(each);
  }
  const inOrder: string[] = [];
  const met = new Set<string>();
  // A file runs as a whole.
  const run = (path: string): void => {
    if (met.has(path)) return;
    met.add(path);
    const own = [...again].filter((each) => each.path === path);
    for (const { path: other, table } of again) {
      if (own.some(({ names }) => names.has(table))) run(other);
    }
    inOrder.push(path);
  };
  for (const { path } of again) if (isAsked(path)) run(path);
  return inOrder;
}
