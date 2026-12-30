/**
 * What a text on a screen says, taken apart: its words, and the numbers and
 * dates between them.
 *
 * Two versions of an app say the same thing in the same place when the words
 * agree: `from 1,501` and `from 1,320` are one text whose number moved. A code
 * with digits in it, such as an item number or a purchase order, is a word: it
 * names a thing and counts nothing.
 */

interface Value {
  /** The number itself, or a date in days. */
  size: number;
  /** What one step of its last digit is worth: 0.1 for `75.5`, 100,000 for `1.6M`. */
  step: number;
  /** A date, and whether it names its year. */
  date?: "with a year" | "without";
}

export interface Reading {
  /** The words, with `…` for each number or date and as for one thing: `from …`, `… item`. */
  shape: string;
  /** The same as they are said, when that is more than a number and its unit: `… items`. */
  words: string;
  values: Value[];
}

const MONTH =
  "(?:jan(?:uary)?|feb(?:ruary)?|mar(?:ch)?|apr(?:il)?|may|june?|july?|aug(?:ust)?|sept?(?:ember)?|oct(?:ober)?|nov(?:ember)?|dec(?:ember)?)\\.?";
/** `Sun, ` before a date is part of it: a date that moves takes its weekday along. */
const WEEKDAY = "(?:(?:mon|tues?|wed(?:nes)?|thu(?:rs)?|fri|sat(?:ur)?|sun)(?:day)?\\.?,?\\s+)?";

/** What a text is made of, the most exact first: the first to match at a place takes it. */
const TOKEN = new RegExp(
  [
    // An address, an id, `#1188` or the version `v1.2` is one word, whatever digits it has.
    "(?<word>https?:\\S+|[0-9a-f]{8}-[0-9a-f-]{27}|#\\w+",
    "(?<![\\p{L}\\d.])(?:v\\d+(?:\\.\\d+)+|\\d+(?:\\.\\d+){2,})(?![\\p{L}\\d])",
    // So are a year and five digits or more without a comma: a post code or an id.
    "(?<![\\p{L}\\p{Sc}\\d.,/:−-]|(?:\\p{Sc}|USD|CAD|EUR|GBP|AUD|CNY)\\s)(?:(?:19|20)\\d{2}|\\d{5,})(?![\\p{L}\\d%/:-]|[.,]\\d)",
    // Letters, then digits: a code. A currency in letters (`CA$12`, `USD1,200`) is not one.
    "(?<![\\p{L}\\d])(?!(?:USD|CAD|EUR|GBP|AUD|CNY)\\d)\\p{L}[\\p{L}_-]*\\d[\\p{L}\\d_-]*)",
    "(?<date>\\b\\d{4}-\\d{2}-\\d{2}(?:[T ]\\d{2}:\\d{2}(?::\\d{2}(?:\\.\\d+)?)?Z?)?",
    `\\b${WEEKDAY}${MONTH}\\s+\\d{1,2}(?![\\d:])(?:,?\\s+\\d{4})?`,
    `\\b${WEEKDAY}\\d{1,2}\\s+${MONTH}(?!\\p{L})(?:,?\\s+\\d{4})?`,
    `\\b${MONTH}\\s+\\d{4}`,
    "\\b\\d{1,2}/\\d{1,2}/\\d{2,4}\\b)",
    "(?<number>(?:(?<![\\p{L}\\d)])[-−+])?\\p{Sc}?(?:\\d[\\d,]*(?:\\.\\d+)?|\\.\\d+)(?:[kmb](?!\\p{L}))?)"
  ].join("|"),
  "giu"
);

/** `1 item` and `2 items` are the same words. */
export const asOne = (words: string): string =>
  words.replace(/(…[^\p{L}\d]+\p{L}{2,}?)s\b/gu, "$1");
/** `(1,200)` is less than nothing in a ledger. `(49%)` stands behind the number that it says more of. */
const LEDGER = /^\((\p{Sc}?\d[\d,.]*)\)$/u;
/** `5M` is five million; `5m` is five metres, or minutes. */
const TIMES: Record<string, number> = { k: 1e3, K: 1e3, M: 1e6, B: 1e9 };

function numberValue(text: string): Value {
  const digits = /[\d,.]+/.exec(text)?.[0].replaceAll(",", "") ?? "0";
  const times = TIMES[text.at(-1) ?? ""] ?? 1;
  const decimals = digits.split(".")[1]?.length ?? 0;
  const size = Number(digits) * times;
  return { size: /^[-−]/.test(text) ? -size : size, step: times / 10 ** decimals };
}

const DAY_MS = 86_400_000;

function dateValue(text: string): Value {
  const hasYear = /\d{4}|\/\d+$/.test(text);
  // Without one it is placed in a leap year, which has every day there is.
  const size = Math.round(Date.parse(hasYear ? text : `${text}, 2024`) / DAY_MS);
  return { size, step: 1, date: hasYear ? "with a year" : "without" };
}

/** What is beside a number and says no more than what it is counted in: `USD`, `d`, `%`. */
const UNIT = /(?<!\p{L})(?:\p{Lu}{3}|\p{L}{1,2})(?!\p{L})/gu;

function readAgain(text: string): Reading {
  const values: Value[] = [];
  let isCode = false;
  const said = text.replace(LEDGER, "-$1").replace(TOKEN, (token, ...rest) => {
    const { word, date, number } = rest.at(-1) as Record<string, string | undefined>;
    if (word !== undefined) isCode = true;
    if (date !== undefined) values.push(dateValue(date));
    if (number === undefined) return date === undefined ? token : "…";
    values.push(numberValue(number));
    // A currency sign and a unit are words; a plus, a minus and a `K` belong to the number.
    return `${/\p{Sc}/u.exec(token)?.[0] ?? ""}…${/[mb]$/.exec(token)?.[0] ?? ""}`;
  });
  const isNumber = values.length > 0 && !isCode && !/\p{L}/u.test(said.replace(UNIT, ""));
  return { shape: asOne(said), words: isNumber ? "" : said, values };
}

/** A list says the same few hundred texts over and over. */
const read = new Map<string, Reading>();

export function readingOf(text: string): Reading {
  const reading = read.get(text) ?? readAgain(text);
  read.set(text, reading);
  return reading;
}

/** `31%`, `$31` and `~31` are three things, and so are `▲ 5` and `▼ 5`. A dot or a dash says nothing. */
const WORDS = /[\p{L}\p{N}]+|[\p{Sc}%*~≈±<>≤≥↑↓▲▼]/gu;

/** Its words, digits and such signs, each with a space around it, without capitals. */
export const plain = (text: string): string =>
  (text.toLowerCase().match(WORDS) ?? []).map((word) => ` ${word} `).join("");

/** Whether one may have been written for the other: a third of all their words is in both, `of` and `in` aside. */
export function areAlike(a: string, b: string): boolean {
  const [old, now] = [a, b].map((text) => new Set(plain(text).match(/\S*\d\S*|\S{3,}/g)));
  const shared = [...(old ?? [])].filter((word) => now?.has(word)).length;
  return shared > 0 && shared * 3 >= (old?.size ?? 0) + (now?.size ?? 0) - shared;
}

/** Whether it says anything but a number, a date, or a unit. A code names a thing as words do. */
export const hasWords = (text: string): boolean => /[\p{L}\d]/u.test(readingOf(text).words);

/** There is no text, or it says that there is nothing here: a dash, or `n/a`. */
export const isEmpty = (text: string): boolean => /^(?:[-–—−]*|n\/?a|none)$/i.test(text);

/** Whether a person reads anything in it: a comma between two links is nothing to compare. */
export const saysSomething = (text: string): boolean => /[\p{L}\p{N}]/u.test(text) || isEmpty(text);

/** How a text with numbers in it became another. */
export type Way =
  | "same"
  | "lower"
  | "higher"
  | "earlier"
  | "later"
  | "rounded another way"
  /** Its numbers went different ways, or are counted in something else now. */
  | "changed"
  | "now empty"
  | "no longer empty";

/** In days: two dates without a year are never taken to be further apart than this. */
const HALF_YEAR = 183;

function apart(before: Value, after: Value): number {
  const by = after.size - before.size;
  const isShort = before.date !== "without" || after.date !== "without";
  if (isShort || Math.abs(by) <= HALF_YEAR) return by;
  return by > 0 ? by - 365 : by + 365;
}

function wayOf(before: Value, after: Value): Way {
  const by = apart(before, after);
  if (before.step !== after.step) {
    // A hair more than half: 75.5 is not held in a computer exactly.
    const half = (Math.max(before.step, after.step) / 2) * (1 + 1e-9);
    if (Math.abs(by) <= half) return "rounded another way";
  }
  if (by === 0) return "same";
  if (before.date) return by < 0 ? "earlier" : "later";
  return by < 0 ? "lower" : "higher";
}

/** How it went, and how far the number that moved most did, to put the largest first. */
export interface Change {
  way: Way;
  by: number;
}

/** How `before` became `after` as a number; `undefined` when it is the words that differ. */
export function changeOf(before: string, after: string): Change | undefined {
  const [a, b] = [readingOf(before), readingOf(after)];
  const isPlain = ({ words, values }: Reading) => words === "" && values.length > 0;
  const most = Math.max(...[...a.values, ...b.values].map(({ size }) => Math.abs(size)));
  if (isPlain(a) && isEmpty(after)) return { way: "now empty", by: most };
  if (isPlain(b) && isEmpty(before)) return { way: "no longer empty", by: most };
  const isAlike =
    a.shape === b.shape && a.values.every(({ date }, at) => !date === !b.values[at]?.date);
  if (!isAlike) return isPlain(a) && isPlain(b) ? { way: "changed", by: most } : undefined;
  if (a.values.length === 0) return undefined;
  const pairs = a.values.map((value, at) => [value, b.values[at] as Value] as const);
  const ways = new Set(pairs.map(([old, now]) => wayOf(old, now)));
  ways.delete("same");
  const [way = "same", ...more] = ways;
  const by = Math.max(...pairs.map(([old, now]) => Math.abs(apart(old, now))));
  return { way: more.length > 0 ? "changed" : way, by };
}
