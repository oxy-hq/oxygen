/**
 * A query cut into its parts: the columns it makes, the tables it reads, and
 * what decides its rows. Only the outline is read, which every kind of SQL
 * shares; what is inside an expression stays as it is written.
 */

import { isName, isSign, isWord, reaches, type SqlToken, split } from "./tokens.js";

/** One entry of a SELECT list. */
export interface Column {
  /** Absent when the database would make one up. */
  name?: string;
  tokens: SqlToken[];
  /**
   * `*` or `t.*`: it passes on every column of its source, or of all, but for some.
   * One with a `REPLACE` has some of them made anew.
   */
  star?: { of?: string; without: ReadonlySet<string>; isAnew?: boolean };
}

export interface Source {
  alias: string;
  /** How it is joined to those before it, `left join`; empty for the first. */
  join: string;
  table?: string;
  query?: Query;
  /** What its columns are called here, by their place: `AS t(a, b)`. */
  names?: string[];
  /** All that is written of it but for its query and the words that join it. */
  tokens: SqlToken[];
  /** Of that, what stands behind its names; all of it when it is neither a table nor a query. */
  more: SqlToken[];
}

export interface Clause {
  /** `where`, `group by`, `union` … */
  word: string;
  tokens: SqlToken[];
}

/** One SELECT. */
export interface Select {
  /** The queries in front of it: `WITH name AS (…)`. */
  named: ReadonlyMap<string, Query>;
  columns: Column[];
  sources: Source[];
  /** What else decides its rows, and how those are put together with the rows of others. */
  rows: Clause[];
}

/** The SELECTs of a `UNION`; mostly just one. */
export type Query = Select[];

const CLAUSE = /^(?:select|from|prewhere|where|group|having|window|qualify|order|limit|offset)$/;
const SET = /^(?:union|intersect|except)$/;
/** `UNION ALL` leaves every row where it is; the others hold whole rows against each other. */
export const BY_ROWS = /^(?:union(?! all)|intersect|except)/;
/** In these no SELECT is more than another one, wherever it stands. */
const UNION = /^(?:union(?: all| distinct)?)?$/;
const ALL_COLUMNS: Column = { tokens: [], star: { without: new Set() } };

const inBrackets = (tokens: readonly SqlToken[], at: number): SqlToken[] =>
  tokens.slice(at + 1, reaches(tokens, at));

/** The names in the brackets of `t(a, b)`, when there are some at `at`. */
export const namesAt = (tokens: readonly SqlToken[], at: number): string[] | undefined =>
  isSign(tokens[at], "(")
    ? split(inBrackets(tokens, at), ",").map(([name]) => name?.text ?? "")
    : undefined;

/** Whether a query stands here, in brackets or not; `(SELECT …) a JOIN b` is none. */
export function startsQuery(tokens: readonly SqlToken[], at: number): boolean {
  if (isSign(tokens[at], "(")) {
    const behind = tokens[reaches(tokens, at) + 1];
    const isTable = isName(behind) && !CLAUSE.test(behind.text) && !SET.test(behind.text);
    return !isTable && startsQuery(tokens, at + 1);
  }
  return (
    isWord(tokens[at], "select", "with", "from") ||
    (isWord(tokens[at], "values") && isSign(tokens[at + 1], "("))
  );
}

/** Whether a word that starts something stands here, and is not the name of a column. */
const isStart = (tokens: readonly SqlToken[], at: number, words: RegExp): boolean =>
  tokens[at]?.kind === "word" && words.test(tokens[at]?.text ?? "") && !isSign(tokens[at - 1], ".");

function startsClause(tokens: readonly SqlToken[], at: number): boolean {
  // The first word says what it is, `VALUES` for example.
  if (at === 0) return true;
  if (!isStart(tokens, at, CLAUSE)) return false;
  if (isWord(tokens[at], "group", "order")) return isWord(tokens[at + 1], "by");
  // `a IS DISTINCT FROM b` compares.
  return !(isWord(tokens[at - 1], "distinct") && isWord(tokens[at - 2], "is", "not"));
}

/** `SELECT * EXCEPT (a)` leaves columns out; `… EXCEPT SELECT …` leaves rows out. */
const startsSet = (tokens: readonly SqlToken[], at: number): boolean =>
  isStart(tokens, at, SET) && (!isSign(tokens[at + 1], "(") || startsQuery(tokens, at + 1));

/**
 * Cuts at the words that `starts` finds outside of all brackets. Each piece has
 * the words it starts with, and the first may have none.
 */
function cutAt(tokens: SqlToken[], starts: typeof startsClause, more: RegExp): Clause[] {
  const clauses: Clause[] = [{ word: "", tokens: [] }];
  for (let at = 0; at < tokens.length; ) {
    let end = reaches(tokens, at) + 1;
    if (starts(tokens, at)) {
      while (isStart(tokens, end, more)) end++;
      const words = tokens.slice(at, end).map(({ text }) => text);
      clauses.push({ word: words.join(" "), tokens: [] });
    } else clauses.at(-1)?.tokens.push(...tokens.slice(at, end));
    at = end;
  }
  return clauses.filter(({ word, tokens: own }) => word !== "" || own.length > 0);
}

const calls = (tokens: readonly SqlToken[], names: RegExp): boolean =>
  tokens.some(({ text }, at) => names.test(text) && isSign(tokens[at + 1], "("));

/** Words that can end an expression, and so are no name for it. */
const NO_ALIAS =
  /^(?:end|null|true|false|precision|zone|varying|desc|asc|year|quarter|month|week|day|hour|minute|second)$/;

function columnOf(tokens: SqlToken[]): Column {
  const last = tokens.at(-1);
  const before = tokens.at(-2);
  // `COLUMNS('a|b') AS "most_\0"` makes several, and each has a name of its own.
  if (!isName(last) || calls(tokens, /^columns$/)) return { tokens };
  if (isWord(before, "as")) return { name: last.text, tokens: tokens.slice(0, -2) };
  if (!before || isSign(before, ".")) return { name: last.text, tokens };
  if (last.kind === "word" && NO_ALIAS.test(last.text)) return { tokens };
  return { name: last.text, tokens: tokens.slice(0, -1) };
}

/** `* EXCLUDE (a) REPLACE (b + 1 AS b)`: a star, and what it makes anew. */
function columnsOf(tokens: SqlToken[]): Column[] {
  const starAt = isSign(tokens[1], ".") ? 2 : 0;
  if (!isSign(tokens[starAt], "*")) return [columnOf(tokens)];
  const listBehind = (...words: string[]): SqlToken[][] => {
    const at = tokens.findIndex((token) => isWord(token, ...words)) + 1;
    if (at === 0) return [];
    return split(isSign(tokens[at], "(") ? inBrackets(tokens, at) : tokens.slice(at), ",");
  };
  const without = new Set(listBehind("exclude", "except").map(([name]) => name?.text ?? ""));
  const anew = listBehind("replace", "rename").map(columnOf);
  const star = { without, ...(starAt > 0 && { of: tokens[0]?.text }), isAnew: anew.length > 0 };
  return [{ tokens, star }, ...anew];
}

/** In a SELECT list, these make several rows of one. */
const MAKES_ROWS = /^(?:unnest|arrayjoin|generate_series)$/;
/** What makes one value of all rows. */
const ADDS_UP =
  /^(?:count|sum|min|max|avg|median|any_value|arg_max|arg_min|bool_or|bool_and|string_agg|array_agg)$/;

const makesRows = (tokens: readonly SqlToken[]): boolean => calls(tokens, MAKES_ROWS);

/** Whether an expression makes one value of all rows by itself, and not in a query of its own. */
export function addsUpRows(tokens: readonly SqlToken[]): boolean {
  const own: SqlToken[] = [];
  for (let at = 0; at < tokens.length; at++) {
    if (isSign(tokens[at], "(") && startsQuery(tokens, at + 1)) at = reaches(tokens, at);
    else own.push(...tokens.slice(at, at + 1));
  }
  return calls(own, ADDS_UP);
}

/** A window leaves every row where it is, and a query in brackets adds up rows of its own. */
const addsUp = ({ tokens }: Column): boolean =>
  calls(tokens, ADDS_UP) && !tokens.some((token) => isWord(token, "over", "select"));

/** Whether it has one row whatever it reads: it reads nothing, or adds up all of it. */
export const hasOneRow = ({ sources, columns, rows }: Omit<Select, "named">): boolean =>
  sources.length === 0
    ? rows.length === 0
    : rows.every(({ word }) => word === "where") && columns.some(addsUp);

const JOIN =
  /^(?:join|inner|left|right|full|cross|natural|asof|semi|anti|any|all|global|positional|outer|array)$/;

/** Whether a word of a join stands here; `left(name, 2)` is a function. */
const isJoining = (tokens: readonly SqlToken[], at: number): boolean =>
  isSign(tokens[at], ",") ||
  (tokens[at]?.kind === "word" &&
    JOIN.test(tokens[at]?.text ?? "") &&
    !isSign(tokens[at - 1], ".") &&
    (isWord(tokens[at], "join") || !isSign(tokens[at + 1], "(")));

/** Words behind a source that are no name for it. */
const NO_NAME = /^(?:on|using|final|pivot|unpivot|tablesample|sample)$/;

/** What stands at `at`: the name of a table, a query in brackets, or a function that gives rows. */
function subjectAt(tokens: SqlToken[], at: number): { table?: string; query?: Query; end: number } {
  if (isSign(tokens[at], "(") && startsQuery(tokens, at + 1)) {
    return { query: readQuery(inBrackets(tokens, at)), end: reaches(tokens, at) + 1 };
  }
  let end = at + 1;
  while (isSign(tokens[end], ".")) end += 2;
  if (!isName(tokens[at]) || isSign(tokens[end], "(")) return { end: reaches(tokens, end) + 1 };
  const name = tokens.slice(at, end).map(({ text }) => text);
  return { table: name.join(""), end };
}

function sourceIn(tokens: SqlToken[]): Source {
  let at = 0;
  while (isJoining(tokens, at)) at++;
  const join = tokens.slice(0, at).map(({ text }) => text);
  if (isWord(tokens[at], "lateral")) at++;
  const { table, query, end } = subjectAt(tokens, at);
  const hasName = table !== undefined || query !== undefined;
  let behind = end;
  while (isWord(tokens[behind], "final", "as")) behind++;
  const name = tokens[behind];
  const alias = isName(name) && !NO_NAME.test(name.text) ? name.text : undefined;
  if (alias !== undefined) behind++;
  const names = alias === undefined ? undefined : namesAt(tokens, behind);
  if (names) behind = reaches(tokens, behind) + 1;
  return {
    alias: alias ?? table?.split(".").at(-1) ?? "",
    // `a, b` and `INNER` are other ways to write it.
    join: join
      .join(" ")
      .replace(",", "cross join")
      .replace(/\b(?:inner|outer) /, ""),
    table,
    query,
    names,
    tokens: tokens.slice(query ? end : at),
    more: tokens.slice(hasName ? behind : at)
  };
}

function sourcesIn(tokens: SqlToken[]): Source[] {
  const sources: SqlToken[][] = [];
  for (let at = 0; at < tokens.length; at = reaches(tokens, at) + 1) {
    const isNew = isJoining(tokens, at) && !(at > 0 && isJoining(tokens, at - 1));
    if (isNew || at === 0) sources.push([]);
    sources.at(-1)?.push(...tokens.slice(at, reaches(tokens, at) + 1));
  }
  return sources.map(sourceIn);
}

function selectOf(tokens: SqlToken[], named: Select["named"]): Select {
  const clauses = cutAt(tokens, startsClause, /^by$/);
  const get = (name: string): SqlToken[] | undefined =>
    clauses.find(({ word }) => word === name)?.tokens;
  const list = get("select") ?? [];
  const isDistinct = isWord(list[0], "distinct");
  const isFirstOf = isDistinct && isWord(list[1], "on");
  const from = isFirstOf ? reaches(list, 2) + 1 : Number(isDistinct);
  const columns = split(list.slice(from), ",");
  // An order alone moves no number.
  const isRows = ({ word }: Clause): boolean =>
    !/^(?:select|from|order by)$/.test(word) ||
    (word === "order by" && (isFirstOf || Boolean(get("limit"))));
  return {
    named,
    columns: get("select") ? columns.flatMap(columnsOf) : [ALL_COLUMNS],
    sources: sourcesIn(get("from") ?? []),
    rows: [
      ...(isDistinct ? [{ word: "distinct", tokens: list.slice(1, from) }] : []),
      ...columns.filter(makesRows).map((own) => ({ word: "unnest", tokens: own })),
      ...clauses.filter(isRows)
    ]
  };
}

/** `name(a, b) AS (…)` is `SELECT * FROM (…) AS name(a, b)`. */
const renamed = (query: Query, alias: string, names: string[]): Query => {
  const source = { alias, join: "", query, names, tokens: [], more: [] };
  return [{ named: new Map(), columns: [ALL_COLUMNS], sources: [source], rows: [] }];
};

/** Reads `WITH name AS (…), …`; what follows it starts at `end`. */
function namedIn(tokens: SqlToken[]): { named: Map<string, Query>; end: number } {
  const named = new Map<string, Query>();
  if (!isWord(tokens[0], "with")) return { named, end: 0 };
  let at = isWord(tokens[1], "recursive") ? 2 : 1;
  for (;;) {
    const name = tokens[at]?.text ?? "";
    const names = namesAt(tokens, at + 1);
    while (at < tokens.length && !isWord(tokens[at], "as")) at = reaches(tokens, at) + 1;
    // `AS MATERIALIZED (…)`
    while (at < tokens.length && !isSign(tokens[at], "(")) at++;
    const query = readQuery(inBrackets(tokens, at));
    named.set(name, names ? renamed(query, name, names) : query);
    at = reaches(tokens, at) + 1;
    if (!isSign(tokens[at], ",")) return { named, end: at };
    at++;
  }
}

/** `names` are those that its columns have where its rows go. */
export function readQuery(tokens: SqlToken[], names?: string[]): Query {
  if (names) {
    const query = readQuery(tokens);
    const own = query[0]?.columns.map(({ name = "" }) => name);
    return own?.join() === names.join() ? query : renamed(query, "", names);
  }
  const { named, end } = namedIn(tokens);
  const parts = cutAt(tokens.slice(end), startsSet, /^(?:all|distinct|by|name)$/);
  const byRows = parts.find(({ word }) => BY_ROWS.test(word))?.word;
  return parts.flatMap(({ word, tokens: own }) => {
    // `(SELECT …) UNION (SELECT …)`: its SELECTs are SELECTs of the whole.
    const isWrapped = isSign(own[0], "(") && startsQuery(own, 1);
    const [first, ...more] = isWrapped ? readQuery(inBrackets(own, 0)) : [selectOf(own, new Map())];
    if (!first) return [];
    const between = [UNION.test(word) ? undefined : word, byRows].flatMap((each) =>
      each ? { word: each, tokens: [] } : []
    );
    return [{ ...first, rows: [...between, ...first.rows] }, ...more].map((select) => ({
      ...select,
      named: new Map([...named, ...select.named])
    }));
  });
}
