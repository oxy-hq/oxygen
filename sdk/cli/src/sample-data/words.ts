/**
 * The words a text column takes, and what its codes look like, as far as the
 * data model shows them: in samples, in descriptions, and in the SQL that
 * compares the column with a word.
 */

import type { Column, Columns } from "./columns.js";

/**
 * A column that holds a code: each row has its own, so the model's samples only
 * show the look. `sku_ca` is the code in one of the countries it is sold in.
 */
const CODE =
  /(^|_)(id|number|code|key|no|guid|uuid|order)$|(^|_)(sku|asin|s?upc|ean|gtin|isbn|barcode)(_[a-z]{2,3})*$|^(item|product|customer|client|vendor|supplier|entity|tran|transaction|order|invoice|user|employee|store|location|account|class|department)id$/;

export const isCode = ({ name }: Pick<Column, "name">): boolean => CODE.test(name.toLowerCase());

/** The dates a report covers or was made on: the same in every row, so they tell no row apart. */
export const isReportDate = (name: string): boolean =>
  /^(\w+_)?(export|report|load|start|end|window|period)(ed)?_(date|day|start|end)$/.test(name);

/** `CS-1001` of "The shop's own code, e.g. `CS-1001`". */
const EXAMPLE = /e\.g\.\s*['"`]?([A-Za-z]{0,6}-?\d{2,}[\w-]*)/;

/** A code as the model shows one, for made-up ones to look like; `undefined` when it shows none. */
export function lookOf(column: Column): string | undefined {
  const [sample] = column.samples;
  if (sample !== undefined && /\d/.test(sample)) return sample;
  return column.says.match(EXAMPLE)?.[1];
}

const QUOTED = /(?:^|[\s(,;])['"`‘“]([^'"`’”]{1,40})['"`’”](?=[\s.,;:)=]|$)/g;
const LIKE_THIS = /e\.g\.\s*['"`‘“]([^'"`’”]{2,40})['"`’”]/g;
const NO_WORD = /^(null|true|false|)$/i;
/** A piece of SQL, the look of a date, a place for a word, or a piece of one: quoted, but no word. */
const NO_WHOLE_WORD = /\w\(|YYYY|<\w[^>]*>|^\s|\s$/;

const found = (text: string, pattern: RegExp): string[] =>
  [...text.matchAll(pattern)].map(([, word]) => word as string);

/** A word or two: `open`, `Half full`, `25-100`. */
const SOME_WORD = "[^\\s'\"`,.;:()|]{1,24}(?: [^\\s'\"`,.;:()|]{1,24})?";
/** `SMALL, MEDIUM or LARGE for boxes.` and `The age in weeks: <2, 2-8 or >=8.` */
const LISTED = new RegExp(
  `(?:^|[:,(] ?)(${SOME_WORD}(?:, ${SOME_WORD})*,? or ${SOME_WORD})(?=[.,;:(]| for |$)`
);
/** `Where it lies (shelf, back room, etc.)` */
const SOME_OF_ALL = new RegExp(`\\((${SOME_WORD}(?:, ${SOME_WORD})+),? (?:etc|\\.\\.\\.|…)`);

/** The words a description lists without quotes. */
const listedIn = (says: string): string[] =>
  (says.match(LISTED) ?? says.match(SOME_OF_ALL))?.[1]?.split(/,? or |, /) ?? [];

/** The words a description quotes. One alone is as often a word about the column as one in it. */
function quotedIn(column: Column, names: ReadonlySet<string>): string[] {
  const { says, kind } = column;
  if (kind !== "text") return [];
  const listed = listedIn(says);
  if (listed.length) return listed;
  const usable = (word: string): boolean =>
    !names.has(word) &&
    !NO_WORD.test(word) &&
    !NO_WHOLE_WORD.test(word) &&
    !/[_.]\w+[_.]/.test(word);
  const all = plainWords(found(says, QUOTED).filter(usable));
  return all.length > 1 ? all : found(says, LIKE_THIS).filter(usable);
}

/** A code such as `AB-014` is one row somebody wrote about, not one of the words. */
const plainWords = (words: string[]): string[] =>
  words.filter((word) => !/[A-Z]+-?\d{2,}|\d{3,}-\d{3,}/.test(word));

/**
 * Every word the model shows for this column, the usual ones first. `names`
 * are the model's own names, which descriptions quote too.
 */
export function wordsOf(column: Column, names: ReadonlySet<string>): string[] {
  const code = isCode(column) && lookOf(column) !== undefined;
  const words = [
    ...column.words,
    ...(code ? [] : column.samples),
    ...(code || column.closed ? [] : quotedIn(column, names).sort())
  ];
  return [...new Set(words)].filter((word) => !NO_WORD.test(word));
}

/** Takes in the words a view's own SQL gives its columns. */
export function addWords(columns: Columns | undefined, words: Map<string, string[]>): void {
  for (const [name, all] of words) {
    const column = columns?.get(name);
    if (column?.kind !== "text") continue;
    column.words = new Set([...column.words, ...all]);
    column.closed = true;
  }
}

/** What follows is an example, not the list. */
const FOR_EXAMPLE = /\be\.g\.|\bsuch as\b|\bfor example\b|\blike\b/i;

/**
 * The words of a column that has a short list of its own, such as a channel;
 * `undefined` when it has none, or when what is shown is only an example.
 */
export function ownList(column: Column, names: ReadonlySet<string>): string[] | undefined {
  if (column.kind !== "text" || isCode(column)) return undefined;
  if (/name|title/.test(column.name)) return undefined;
  const shown = column.words.size + column.samples.length;
  if (!shown && FOR_EXAMPLE.test(column.says)) return undefined;
  const words = wordsOf(column, names);
  return words.length > 1 && words.length <= 12 ? words : undefined;
}

/** Names of columns that hold something else in every table. */
export const ANY_TABLE =
  /^(id|key|code|number|name|title|label|value|total|status|state|type|kind|source|description|notes?|memo|reason|text)$/;

/**
 * A column that shows no words takes those of another one of its name, the one with the most. All
 * of one name have them in the same order, or sales by channel would differ from table to table.
 */
export function shareWords(tables: Iterable<Columns>, names: ReadonlySet<string>): void {
  const alike = new Map<string, Column[]>();
  for (const column of [...tables].flatMap((columns) => [...columns.values()])) {
    if (column.kind !== "text" || isCode(column)) continue;
    alike.set(column.name, [...(alike.get(column.name) ?? []), column]);
  }
  for (const columns of alike.values()) {
    const lists = columns.map((column) => wordsOf(column, names));
    // The samples show the usual ones first.
    const inOrder = [...new Set([...columns.flatMap(({ samples }) => samples), ...lists.flat()])];
    const [longest = []] = [...lists].sort((a, b) => b.length - a.length);
    columns.forEach((column, at) => {
      const own = lists[at] as string[];
      const isOther = own.length > 0 || ANY_TABLE.test(column.name);
      const words = isOther ? own : longest;
      column.words = new Set(inOrder.filter((word) => words.includes(word)));
    });
  }
}
