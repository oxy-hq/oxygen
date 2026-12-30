/**
 * The SQL an app sends, read out of its own source files before it sends any.
 *
 * What a table holds is only known from the queries that read it. Read one by
 * one, each query would see another table; read together beforehand, they all
 * see the same one, whatever is asked first.
 */

import { readFileSync } from "node:fs";
import { filesUnder } from "./data-model.js";
import { textsIn } from "./source-texts.js";
import { ANY_TABLE } from "./words.js";

/** A source file; a test or a file of types sends nothing. */
const SOURCE = /(?<!\.(test|spec|d))\.(m|c)?[jt]sx?$/;
const NOT_THE_APP = /^(node_modules|dist|out|build|coverage|public|test|tests|e2e|\..*)$/;
/** Nobody writes a source file this long by hand. */
const MOST_BYTES = 1_000_000;

/** The texts of the app's own source files. */
const sourcesOf = (dir: string): string[] =>
  filesUnder(dir, SOURCE, NOT_THE_APP)
    .map((file) => readFileSync(file, "utf8"))
    .filter((source) => source.length < MOST_BYTES);

/** A text that reads from something. */
const READS_FROM = /\b(select|with)\b[\s\S]*\bfrom\b/i;

/** `const ORDERS = "shop.orders"` and `orders: "shop.orders"`: how sources name their tables. */
const NAMED = /\b(\w+)\s*(?::\s*string\s*)?[:=]\s*(["'`])([A-Za-z_][\w.]*)\2/g;

/** `status VARCHAR, -- open | closed`: what a migration says of a column. */
const LISTED = /^\s*"?(\w+)"?\s+\w[^\n]*--\s*([\w-]+(?: \| [\w-]+)+)/;
const CREATED = /\bcreate\s+table\s+(?:if\s+not\s+exists\s+)?"?([\w.]+)/i;

/**
 * The words the app's own migrations list for a column, by `shop.orders.status`,
 * and by `status` alone when other tables may call the same thing so.
 */
export function listedWords(migrations: string[]): Map<string, string[]> {
  const lists = new Map<string, string[]>();
  let table = "";
  for (const line of migrations.flatMap((sql) => sql.split("\n"))) {
    table = line.match(CREATED)?.[1] ?? table;
    const [, column, words] = line.match(LISTED) ?? [];
    if (!column || !words) continue;
    lists.set(`${table}.${column}`, words.split(" | "));
    if (!ANY_TABLE.test(column) && !lists.has(column)) lists.set(column, words.split(" | "));
  }
  return lists;
}

const VIEW =
  /\bcreate\s+(?:or\s+replace\s+)?view\s+(?:if\s+not\s+exists\s+)?([\w.]+)\s+as\s+([^;]+)/gi;

/**
 * The SQL of each view the app's own migrations make, by its name. One that
 * counts or adds up is left out: its made-up rows are sums already.
 */
export function viewsIn(migrations: string[]): Map<string, string> {
  const written = migrations.map((sql) => sql.replace(/--.*$/gm, "")).join("\n;\n");
  const views = [...written.matchAll(VIEW)].map(([, name = "", sql = ""]) => [name, sql] as const);
  return new Map(views.filter(([, sql]) => !/\b(count|sum)\s*\(/i.test(sql)));
}

/**
 * The names of a source that stand for a text. One that stands for several,
 * such as a table that may be read from either of two places, has the first.
 */
function constantsIn(sources: string[]): Map<string, string> {
  const values = new Map<string, string>();
  for (const source of sources) {
    for (const [, name = "", , value = ""] of source.matchAll(NAMED)) {
      if (!values.has(name)) values.set(name, value);
    }
  }
  return values;
}

/** What may stand for a value the code works out, by the text before it and after it. */
type Filler = (before: string, after: string) => string;

/** A template with each `${…}` filled in: with the text its name stands for, or by `filler`. */
function filledIn(text: string, constants: Map<string, string>, filler: Filler): string {
  let kept = "";
  let at = 0;
  while (at < text.length) {
    const hole = text.indexOf("${", at);
    if (hole < 0) return kept + text.slice(at);
    let end = hole + 2;
    for (let depth = 1; end < text.length && depth > 0; end++) {
      if (text[end] === "{") depth++;
      if (text[end] === "}") depth--;
    }
    const name = text.slice(hole + 2, end - 1).match(/^[\w.]*?(\w+)$/)?.[1] ?? "";
    kept += text.slice(at, hole);
    kept += constants.get(name) ?? filler(kept, text.slice(end));
    at = end;
  }
  return kept;
}

const NAMES_TABLE = /(\b(from|join|into)\s+|\.)$/i;
const WANTS_VALUE =
  /([=<>(,|+*/-]|\b(select|distinct|and|or|where|on|then|else|when|by|in|not|between|like))\s*$/i;
const ENDS_VALUE =
  /^\s*([,)=<>|+*/-]|(as|and|or|then|else|end|from|is|in|between|like|asc|desc)\b|$)/i;

/** The name of a table, a value, or nothing, by the place it is in. */
const byPlace: Filler = (before, after) => {
  if (NAMES_TABLE.test(before)) return "x";
  return WANTS_VALUE.test(before) && ENDS_VALUE.test(after) ? "NULL" : "";
};

/** The ways to fill a text in. A filler must say nothing about a column. */
const FILLERS: Filler[] = [byPlace, () => "NULL", () => "x", () => ""];

/** The SQL texts in the source files of the app in `dir`, each in the ways it may read when sent. */
export function writtenSql(dir: string): string[][] {
  const sources = sourcesOf(dir);
  const constants = constantsIn(sources);
  const texts = new Map<string, string[]>();
  for (const source of sources) {
    if (!/\bfrom\b/i.test(source)) continue;
    for (const written of textsIn(source)) {
      const text = written.replace(/\\n/g, "\n").replace(/\\(.)/g, "$1");
      if (!READS_FROM.test(text)) continue;
      texts.set(text, [...new Set(FILLERS.map((filler) => filledIn(text, constants, filler)))]);
    }
  }
  return [...texts.values()];
}
