/**
 * Which columns tell the rows of a table apart: one row per item and day, one
 * per line of an order.
 *
 * It is said in more than one place. In the order they are trusted: the SQL
 * that puts the key together, the words "one row per …", the key alone, and
 * last what the table points at.
 */

import type { Column, Columns } from "./columns.js";
import { isMap } from "./links.js";
import type { Described, Known, Link } from "./row-shape.js";
import { kindOf, singular } from "./things.js";
import { isCode, isReportDate, ownList } from "./words.js";

/** The columns that tell one row from another, and a key the table has beside them. */
export interface Telling {
  columns: string[];
  key?: string;
  /** The columns the key joins into one text. */
  joins?: string[];
}

const flat = (text: string): string => text.replace(/\s+/g, " ").trim();

/** A day, or a text the model says is a day or a month. */
export const holdsDays = (column: Column | undefined): boolean =>
  column !== undefined &&
  (/^(date|datetime|month|dayNumber|dayText)$/.test(column.kind) ||
    /YYYY-MM/.test(column.says) ||
    column.samples.some((sample) => /^\d{4}-\d{2}(-\d{2})?$/.test(sample)));

const isRowsDay = (column: Column | undefined): boolean =>
  column !== undefined && holdsDays(column) && !isReportDate(column.name);

/** When a row was written or stops to count says nothing of what it is about. */
const NOT_ROWS_DAY = /creat|updat|load|sync|post|modif|delet|archiv|valid|effective|expir/;

// ---- "one row per SKU per day"

const TIME = /^(day|date|morning|night|week|month)$/;

const lowerWords = (text: string): string[] =>
  (text.toLowerCase().match(/[a-z0-9]+/g) ?? []).map(singular);

/** What follows says more about the rows, not what they are one of. */
const SAYS_MORE =
  /,?\s+(?:over|with|from|whose|where|which|that|so|since|as|but|to|until|behind|(?:for|on|at|in)(?! (?:each|every)\b))\s.*$/i;
/** `SKU per day`, `line of an order`, `item on each order`: two things. */
const BETWEEN =
  /\s+(?:x|×|per|and|by|of an?|(?:for|on|at|in|of) (?:each|every))\s+|,\s*(?:and\s+)?|\s*×\s*/i;
/** `showing every cost` is no thing; `listing SKU` is one. */
const DOES = /^(?!listing)\w+ing\s/i;

/** As many things as a row is about at once. */
const MOST_PARTS = 5;

/** `SKU` and `day` of "One row per SKU per day": the words of each thing named. */
function perWhat(text: string): string[][] {
  const plain = flat(text)
    // `Monthly budgets per store`: a row for each month, too.
    .replace(/^(week|month)ly\b([^.]*?)\bper\b/i, "$2 per $1 and")
    .replace(/\s*\((one row per [^)]*)\)/gi, ", $1.")
    .replace(/\s*\([^)]*\)/g, "");
  const [, said] =
    plain.match(/\bone (?:printed )?row (?:per|for each) ([^.:;—]+)/i) ??
    plain.match(/^[^.]*?\bper ([^.:;—]+)/i) ??
    [];
  if (!said) return [];
  const parts = said
    .replace(SAYS_MORE, "")
    .split(BETWEEN)
    .filter((part) => !DOES.test(part))
    .map(lowerWords)
    .filter((words) => words.length > 0);
  // A longer list names what a row may be, not what all of them are.
  return parts.length > MOST_PARTS ? [] : parts;
}

/** A column named after how a thing is sorted is not the thing itself, unless that is what is said. */
const SORT = /^(type|kind|status|category|count|url|description|state|label)$/;

/** `The vendor's item number`: what a code is the number of. */
const NUMBER_OF = /^(?:the |an? )?((?:\w+'s )?\w+) (?:number|code|id)\b/i;

/** How well a column called by the words in `parts` fits what a row is said to be for. */
function fitOf(column: Column, parts: string[], words: string[], link: Link | undefined): number {
  const telling = parts.filter((part) => !/^(id|number|key|name|code|title)$/.test(part));
  const thing = lowerWords(link && !link.role.includes(":") ? link.thing.replace("_", " ") : "");
  const hits = telling.filter((part) => words.includes(part)).length;
  if (hits === 0 && !thing.some((part) => words.includes(part))) return 0;
  const share = Math.max(hits, 0.5) / Math.max(telling.length, 1);
  const said = hits * 0.3 + (telling.includes(words.at(-1) as string) ? 0.3 : 0);
  const known = (link ? 0.3 : 0) + (isCode(column) ? 0.1 : 0);
  const wordy = /name|title/.test(column.name) ? 0.2 : 0;
  const sorts = parts.some((part) => SORT.test(part) && !words.includes(part)) ? 0.6 : 0;
  return share + said + known - wordy - sorts;
}

function dayColumn(columns: Columns, word: string): string | undefined {
  const days = [...columns.values()].filter(isRowsDay);
  const best =
    days.find(({ name }) => name.includes(word)) ??
    days.find(({ name }) => /date|day/.test(name)) ??
    days[0];
  return best?.name;
}

const ENOUGH = 0.8;

function bestFit(words: string[], columns: Columns, links: Map<string, Link>): string | undefined {
  let best: string | undefined;
  let most = ENOUGH;
  for (const column of columns.values()) {
    const link = links.get(column.name);
    if (column.kind !== "text" && !link) continue;
    const [, numbered = ""] = (link && flat(column.says).match(NUMBER_OF)) || [];
    const calls = [column.name.toLowerCase().split("_").map(singular), lowerWords(numbered)];
    const fitting = Math.max(...calls.map((parts) => fitOf(column, parts, words, link)));
    if (fitting < most || (fitting === most && best)) continue;
    [best, most] = [column.name, fitting];
  }
  return best;
}

/** `store` said, `location_id` there: the one thing of that sort the table points at. */
function sameSort(words: string[], { named }: Described, { things }: Known): string | undefined {
  const { kind } = kindOf(words.join(" "));
  if (!/^(place|firm|person)$/.test(kind)) return undefined;
  const alike = named.filter(({ thing, columns }) => things.kind(thing) === kind && columns[0]);
  return alike.length === 1 ? alike[0]?.columns[0] : undefined;
}

/** The columns that "one row per SKU per day" speaks of, where the model says such a thing. */
function columnsSaid(
  table: Described,
  links: Map<string, Link>,
  known: Known
): string[] | undefined {
  const { columns, view } = table;
  const said = perWhat(view?.description ?? "");
  const chosen = new Set<string>();
  for (const words of said) {
    const time = words.find((word) => TIME.test(word));
    const best = time
      ? dayColumn(columns, time)
      : (bestFit(words, columns, links) ?? sameSort(words, table, known));
    if (best) chosen.add(best);
  }
  return said.length ? [...chosen] : undefined;
}

// ---- the key, and what the table points at

/** `line_no`, `revision`, `click_share_rank`: counted from 1 within something larger, and never far. */
export const PLACE =
  /^(line(_?(no|num|number))?|seq(uence)?|sort(_order)?|ordinal|revision|version|attempt)$|(^|_)(rank|position|place|slot)$/;

/** `bill_lines`: a table with several rows for each row of another one. */
export const HOLDS_LINES = /(^|_)(lines?|items|details?)$/i;

/** Without a data model to say so: what is sold on several platforms has a row for each. */
const sortsOf = ({ columns, view }: Described, names: ReadonlySet<string>): string[] =>
  [...columns.values()]
    .filter((one) => !view && /^(platform|channel)$/.test(one.name) && ownList(one, names))
    .map(({ name }) => name);

/** What the table points at, and its day: all there is to go by when it has no key. */
function pointsAt(table: Described, links: Map<string, Link>, known: Known): string[] {
  const { name, columns, view, named } = table;
  // What each line of a bill is for tells them apart.
  const forWhat = HOLDS_LINES.test(name)
    ? [...links].find(([, { thing }]) => known.things.kind(thing) === "thing")
    : undefined;
  const things = named.length
    ? [...named.flatMap((one) => one.columns), ...(forWhat ? [forWhat[0]] : [])]
    : [...links].flatMap(([column, { role }]) => (role.includes(":") ? [] : [column])).slice(0, 2);
  const day = [...columns.values()].find(
    (column) => isRowsDay(column) && !NOT_ROWS_DAY.test(column.name)
  );
  const byDay = !view || /per .{0,30}(day|date|month|week)/i.test(view.description);
  const sorts = sortsOf(table, known.names);
  return [...new Set([...things, ...sorts, ...(day && byDay ? [day.name] : [])])];
}

/** The parts of a joined key that say what a row is: the day a report was made on does not. */
function telling(parts: string[], columns: Columns): string[] {
  return parts.filter((name) => {
    const column = columns.get(name);
    if (!column || isReportDate(name)) return false;
    return column.kind === "text" || holdsDays(column) || PLACE.test(name);
  });
}

/** A map whose key is several columns has one row for each thing it says another name of. */
function onceForEach(table: Described, keys: string[]): string[] {
  const others = table.named.filter(({ primary }) => !primary).flatMap(({ columns }) => columns);
  return isMap(table) && keys.length > 1 && others.length === 1 ? others : keys;
}

export function tellingColumns(table: Described, links: Map<string, Link>, known: Known): Telling {
  const { columns, named, sql } = table;
  const keys = named.find(({ primary }) => primary)?.columns ?? [];
  const key = keys.length === 1 ? (keys[0] as string) : undefined;
  if (key) {
    const joins = telling(sql?.joined.get(key) ?? [], columns);
    if (joins.length > 1) return { columns: onceForEach(table, joins), key, joins };
  }
  const said = columnsSaid(table, links, known);
  if (said && said.length > 1 && !(key && said.includes(key))) return { columns: said, key };
  if (keys.length) return { columns: onceForEach(table, keys) };
  // One row per stamp, and no column for a stamp: each row is one of its own.
  return { columns: said ?? pointsAt(table, links, known) };
}

/** One row that holds a summary of everything. */
export const isOnlyRow = (text: string): boolean =>
  /\bone row\.|\ba single row\b|\bone row (in all|for everything)\b/i.test(
    flat(text).slice(0, 400)
  );
