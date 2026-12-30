/** What a text column holds, when it is not the name or the code of a thing. */

import { dayText, monthText } from "./calendar.js";
import { below, fraction, pick, type Seed, stir } from "./chance.js";
import type { Column } from "./columns.js";
import { dayMakerAs, instantMaker } from "./dates.js";
import { flagText, yesAndNo } from "./flags.js";
import { CHANGES, type Maker, type Making, seeds, statesOf } from "./making.js";
import {
  asWords,
  firmName,
  nameOf,
  personName,
  placeName,
  productName,
  searchTerm,
  townName
} from "./names.js";
import { oneProductOf } from "./products.js";
import type { State } from "./records.js";
import { kindOf, plainName, stemOf } from "./things.js";
import { lookOf, wordsOf } from "./words.js";

type Text = string | null;

/** One way to fill a text column whose own `words` are these; `undefined` when it does not fit. */
type Way = (column: Column, making: Making, words: string[]) => Maker<Text> | undefined;

/** The same for all rows about the same things; what changes from day to day follows the day, too. */
function byThing(column: Column, making: Making, text: (seed: Seed) => Text): Maker<Text> {
  const seed = seeds(making, column, column.name, { day: CHANGES.test(column.name) });
  return (row) => text(seed(row));
}

// ---- days, and what else is written in a form of its own

const MONTH = /^\d{4}-\d{2}$/;
const DAY = /^\d{4}-\d{2}-\d{2}$/;
const HOLDS_DAY = /(_date|_day|_on|_end|_start|_from|_to|_through)$|^(data_)?as_of$/;
const HOLDS_ADDRESS = /^(ship|sold|bill|deliver)(ed)?_to$|address|addr$/;

const days: Way = (column, making, words) => {
  const { name, says, samples } = column;
  const isDay =
    /YYYY-MM-DD/.test(says) ||
    samples.some((one) => DAY.test(one)) ||
    (HOLDS_DAY.test(name) && !HOLDS_ADDRESS.test(name) && !words.length);
  return isDay ? dayMakerAs(dayText)(column, making) : undefined;
};

const months: Way = (column, making, words) => {
  const isMonth =
    /YYYY-MM|["'`]\d{4}-\d{2}["'`]/.test(column.says) ||
    [...column.samples, ...words].some((one) => MONTH.test(one));
  return isMonth ? dayMakerAs(monthText)(column, making) : undefined;
};

const instants: Way = (column, making, words) => {
  if (!/ISO[- ]?8601/i.test(column.says) && (!/_at$/.test(column.name) || words.length)) {
    return undefined;
  }
  const at = instantMaker(column, making);
  return (row) => {
    const one = at(row);
    return one === null ? null : `${new Date(one).toISOString().slice(0, 19)}Z`;
  };
};

/** `The settings, as JSON text`: only the app knows what goes in, so there is nothing in it. */
const json: Way = ({ says }) => {
  const [described, isList] = says.match(/\bas (?:\w+ )?JSON\b(: \[)?/) ?? [];
  return described ? () => (isList ? "[]" : "{}") : undefined;
};

/** `Every quantity ordered, comma-separated`: whole cases, the smallest order first. */
const quantities: Way = (column, making) => {
  if (!/\b(quantit|unit).*\bcomma-separated\b/i.test(column.says)) return undefined;
  return byThing(column, making, (seed) => {
    const cases = Array.from(
      { length: 4 + below(4, seed) },
      (_, at) => 2 + below(9, stir(seed, at))
    );
    return cases
      .sort((a, b) => a - b)
      .map((many) => 12 * many)
      .join(",");
  });
};

/** `era`: the words the model lists one after the other, each of the later ones for three weeks. */
const eras: Way = ({ name }, { keys: { days }, everywhere }, words) => {
  if (!/(^|_)era$/.test(name) || !days || words.length < 2) return undefined;
  const { today } = everywhere.calendar;
  return (row) => {
    const back = Math.floor((today - (days[row] as number)) / 21);
    return words[Math.max(words.length - 1 - back, 0)] as string;
  };
};

// ---- the column's own words

/** What went wrong and what is out of use are few rows, or the business would look broken. */
const SELDOM =
  /fail|error|reject|bounced|unread|invalid|declined|refused|missing|lost|cancel|void|archive|paused|inactive|disabled|retired|expired|suspended|discontinued/i;
const FEW = 0.08;

/** One of `words`: the first ones more often than the last. */
function oneOf(words: string[]): (seed: Seed) => Text {
  const seldom = words.filter((word) => SELDOM.test(word));
  const others = words.filter((word) => !SELDOM.test(word));
  const usual = others.length ? others : seldom;
  return (seed) => {
    const share = fraction(seed);
    if (seldom.length && share < FEW) return pick(seldom, stir(seed, 1));
    return usual[Math.floor(usual.length * share * Math.sqrt(share))] ?? null;
  };
}

const ownWords: Way = (column, making, words) =>
  words.length ? byThing(column, making, oneOf(words)) : undefined;

/** How much of an order has come when somebody says `word` of it. */
function stateSaid(word: string): State {
  if (/partial|partly/i.test(word)) return "part";
  return /open|nothing|pending (?!bill)/i.test(word) ? "none" : "all";
}

/** `Pending receipt`, `Partially received`, `Closed`: a word that fits what has come of the order. */
const received: Way = (column, making, words) => {
  const state = statesOf(making);
  if (!state || !words.length || !/receiv/i.test([column.name, ...words].join())) return undefined;
  const seed = seeds(making, column, column.name);
  return (row) => oneOf(words.filter((word) => stateSaid(word) === state(row)))(seed(row));
};

// ---- by the name of the column

const mailOf = (seed: Seed): string =>
  `${personName(1 + below(60, seed))
    .toLowerCase()
    .replace(" ", ".")}@example.com`;

/** What a column of such a name holds: one of some words, or a text of its own. The first that fits. */
const BY_NAME: Array<[name: RegExp, holds: string[] | ((seed: Seed) => Text)]> = [
  [/country/, ["US", "US", "CA", "MX", "CN"]],
  [/url|link|image|photo|token|hash|json$/, () => null],
  [/file_?name$/, (seed) => `scan-${1000 + below(9000, seed)}.pdf`],
  [/email|^(from|to|sender|reply_to)(_addr(ess)?)?$/, mailOf],
  [/(^|_)(zip|postal)/, (seed) => String(90_000 + below(990, seed))],
  [/(^|_)(state|region|province)(_code)?$/, ["CA", "CA", "OR", "WA", "NV"]],
  [
    /guid$|(_ids?|_numbers?|_no|_code|_key|_ref|order|number|sku|asin|upc)$/,
    (seed) => String(20_000 + below(900, seed))
  ],
  [/^(utm_)?source$/, ["google", "google", "instagram", "newsletter", "maps"]],
  [/^(utm_)?medium$/, ["cpc", "cpc", "email"]],
  [/time_?zone$/, ["America/Los_Angeles"]],
  [/recurrence|cadence|frequency/, ["daily", "daily", "weekly", "monthly"]],
  [/(^|_)pack(_size)?$/, ["1 ct", "6 ct", "12 ct", "24 ct"]],
  [/(^|_)size$/, ["S", "M", "L"]],
  [HOLDS_ADDRESS, (seed) => `${100 + below(9000, seed)} Main St`],
  [/status|state|stage|phase/, ["Active", "Active", "Active", "Paused"]],
  [/(^|_)(uom|unit|units)$|unit_of/, ["each", "each", "case", "lb"]],
  [/city|town/, (seed) => townName(1 + below(12, seed))],
  [/place|location|store|restaurant/, (seed) => placeName(1 + below(12, seed))],
  [
    /vendor|supplier|company|customer|brand|entity_ref|(business|entity|payee|merchant|landlord|tenant|counterparty)(_legal)?(_name)?$/,
    (seed) => firmName(1 + below(14, seed))
  ],
  [
    /person|employee|manager|owner|author|_by$|reviewer|assignee|(cashier|driver)_name$/,
    (seed) => personName(1 + below(60, seed))
  ],
  [/(^|_)(role|position)(_name)?$|job_?(title|name)$/, ["Manager", "Shift lead", "Crew"]],
  [/(^|_)(type|kind|class|tier|model)$/, ["Standard", "Standard", "Plus"]],
  [/categor|department|parent|(^|_)group$/, ["Everyday", "Seasonal", "Bulk", "Specialty"]],
  [/term|keyword|query|phrase/, (seed) => searchTerm(1 + below(60, seed))]
];

const byName: Way = (column, making) => {
  const name = column.name.toLowerCase();
  // The id that some other system gave a currency means nothing to anybody.
  const currency = /\bid\b/i.test(column.says) ? null : making.everywhere.currency;
  if (/currency/.test(name)) return () => currency;
  const holds = BY_NAME.find(([says]) => says.test(name))?.[1];
  return (
    holds &&
    byThing(column, making, (seed) => (Array.isArray(holds) ? pick(holds, seed) : holds(seed)))
  );
};

/** `device_name`: named after what it is. A `full_name` says nothing of that. */
const NAMES_ANOTHER =
  /^(?!(full|display|descriptive|short|long|legal|friendly|common)_)(?!.*(item|product|goods|menu|dish|sku|listing)).+_(name|title)$/;

/** The name of what the column speaks of. `description` beside the code of a product is what that is called. */
const names: Way = (column, making) => {
  const { name } = column;
  if (NAMES_ANOTHER.test(plainName(name))) {
    const { kind } = kindOf(stemOf(name));
    return byThing(column, making, (seed) => nameOf(kind, 1 + below(24, seed), name));
  }
  if (!/name|title|product|item|description/i.test(name)) return undefined;
  const numbers = oneProductOf(name, making);
  if (numbers) return (row) => productName(numbers[row] as number);
  return byThing(column, making, (seed) => productName(1 + below(60, seed)));
};

/** What somebody noted, or has to do. */
const REMARKS = [
  "Reorder with the next truck",
  "Check the delivery",
  "Call the supplier back",
  "Count the shelves again"
];

const remarks: Way = (column, making) => {
  const isTask = column.name === "title" && /task/.test(making.table.name);
  return isTask || /note|memo|comment|reason|text|message|body|subject|why$/i.test(column.name)
    ? byThing(column, making, (seed) => pick(REMARKS, seed))
    : undefined;
};

/** An `id` that names nothing else is that of the row. */
const ids: Way = ({ name }) => (name === "id" ? (row) => String(20_001 + row) : undefined);

/** `Total A`: anything else. */
const plain: Way = (column, making) =>
  byThing(column, making, (seed) => `${asWords(column.name)} ${pick(["A", "B", "C"], seed)}`);

/** The first that fits is taken. */
const WAYS: Way[] = [
  days,
  months,
  instants,
  json,
  quantities,
  eras,
  ids,
  received,
  ownWords,
  byName,
  remarks,
  names,
  plain
];

/** A word or two for a column of names are examples: the rows hold other names. */
const HOLDS_NAMES =
  /(^|_)(vendor|supplier|company|customer|brand|city|store|restaurant|location)(_name)?$/;

/** Every made-up place sells, so none is a warehouse: a list of the stores adds up to the total. */
const allSell = (words: string[]): string[] => (words.includes("store") ? ["store"] : words);

export function textMaker(column: Column, making: Making): Maker<Text> {
  const pair = yesAndNo(column);
  if (pair) return flagText(column, making, pair);
  const shown = lookOf(column) ? [] : allSell(wordsOf(column, making.everywhere.names));
  const areExamples = shown.length < 3 && !column.closed && HOLDS_NAMES.test(column.name);
  let found: Maker<Text> | undefined;
  for (const way of WAYS) found ??= way(column, making, areExamples ? [] : shown);
  return found as Maker<Text>;
}
