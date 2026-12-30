/**
 * What a number is a number of, told from its name and its description: money,
 * units, a share, days. Nothing else says how big a believable one is.
 */

import type { Column } from "./columns.js";
import type { Describing } from "./describing.js";

/** What adds up: ten a day are seventy a week. A price or a share never does. */
export type Adding = "money" | "units" | "count" | "views" | "hours" | "people";
export type Unit = Adding | Describing | "price" | "days" | "month" | "year";

interface Said {
  /** The name, with spaces. */
  name: string;
  /** The description. */
  says: string;
}
type Fits = (said: Said) => boolean;

const named =
  (words: RegExp, butNot?: RegExp): Fits =>
  ({ name }) =>
    words.test(name) && !butNot?.test(name);

const said =
  (words: RegExp): Fits =>
  ({ says }) =>
    words.test(says);

const MONEY_WORDS =
  /sales|revenue|amount|spend|value|\bpaid\b|balance|cogs|\bfees?\b|cost|profit|\bgross\b|\bnet\b|total|budget|\bfund\b|\b(usd|cad|eur|gbp)\b|refund|discount|\btax(es)?\b|\btips?\b|payout|proceeds|dollars|\bextended\b|freight|shipping|postage|commission|deduction|surcharge/;
const UNIT_WORDS =
  /units|qty|quantity|on ?hand|available|stock|inbound|sold|shipped|demand|typical|peak|max|safety|usage|used/i;

/** Things a table counts, as the first word of a name or as its last. */
const COUNTED =
  "orders|pos|lines|shifts|clicks|purchases|conversions|cart adds|checkouts|checks|sessions|transactions|guests|transfers|builds|observations|labels|receipts|visits|reviews";
const COUNT_FIRST = new RegExp(
  `^((open|draft|late|total) )?(${COUNTED}|items|skus|asins|stores)\\b`
);
const COUNT_LAST = new RegExp(`\\b(count|${COUNTED})$`);
/** An amount of money, or a part of something, however it begins. */
const NO_COUNT =
  /(pct|percent|share|rate|ratio|revenue|value|amount|sales|cost|price|rank|days|hours|units)$/;

/** `supplier count`: how many there are of something a business has few of; and what is counted from 1. */
const FEW =
  /\b(supplier|vendor|store|location|warehouse|channel|brand|category|customer)s?( link(ed)?)? count\b|^(platforms|sources|channels|suppliers|vendors) (loaded|counted|reporting|active)$|\b(asins|skus|items|orders|brands|sizes|people|members) (on|per) \w+$|^(items|goods|lines) (price|cost) (up|down)$|\b(revision|version|attempts?|position|seq|sort order|line no)$|\bhours (since|ago|old)\b|\bage hours\b/;

/** How many are in a case, and how many of a part go into one of what it is a part of. */
const PACK =
  /\b(pack|case) (size|qty|quantity|units|count)\b|\b(units? per|moq|multiplier)\b|\bper (kit|set|bundle|assembly|unit|recipe)\b/;

/** `The item's units per day …` */
const EACH_DAY_SAID = /^[^.]{0,40}\bunits (per|a) day\b/i;

/** `latest rate` of an order line is a price; `conversion rate` is a share. */
const PRICED = /\brank\b|wage|hour|unit|last|latest|first|price|pay|\b(cad|usd|eur|gbp)\b/;

/** The first that fits says what the number is. */
const RULES: Array<[unit: Unit, fits: Fits]> = [
  ["pack", named(PACK, /price|cost (of|per)|sales|fee|\bday\b/)],
  ["few", named(FEW)],
  ["seldom", named(/\b(moves|changes|retries|failures|errors)$/)],
  // `Orders behind the median`: a business has some of them for each figure, not hundreds.
  ["sample", said(/^[^.]{0,50}\bbehind (the figures|\w+_median|[^.]+ median)/i)],
  ["income", named(/\b(income|salary)\b/, /net income/)],
  ["people", named(/\b(population|households?|housing units|residents)\b/)],
  ["latitude", named(/\b(lat|latitude)\b/)],
  ["longitude", named(/\b(lng|lon|long|longitude)\b/)],
  ["month", named(/^((report|statement|fiscal|calendar) )?month( (no|num|number))?$/)],
  ["year", named(/^((report|statement|fiscal|calendar) )?year$/)],
  ["percent", named(/pct|percent|busyness/)],
  ["units", said(EACH_DAY_SAID)],
  ["share", named(/share|ratio|\brate\b|portion|\bt?acos\b/, PRICED)],
  ["rank", named(/\brank\b/)],
  [
    "units",
    named(
      /^(units|qty|quantity)\b|\b(units|qty|quantity)$|\bage \d+ (to|plus)\b/,
      /price|cost|value|\bper\b/
    )
  ],
  ["count", named(COUNT_LAST)],
  ["count", named(COUNT_FIRST, NO_COUNT)],
  ["views", named(/impressions|\bviews\b|\b(search|query) volume\b/)],
  // Seven actual units for five expected: how far off a guess was.
  ["ratio", said(/(\w+) ÷ (?:\w+ )?\1\b/i)],
  ["share", said(/\(0\s*(?:[–-]|to)\s*1\)|\bfraction\b|, 0 to 1\b|, a (ratio|share)\b/i)],
  ["price", named(/\b(avg|average|mean) (check|order|ticket|basket)\b|\bper (guest|check)\b/)],
  ["wage", named(/\bwage\b|\b(hourly|pay) rate\b/)],
  ["pack", named(/\b(pack|case)\b|^size$/, /cost|price|sales|fee/)],
  ["percent", said(/^.{0,70}\bpercent(age)?\b|^[\w' ]{0,24}\bt?acos\b/i)],
  ["rating", ({ name, says }) => /rating|score|stars/.test(name) && /star|out of 5/i.test(says)],
  ["score", named(/rating|score|stars/)],
  ["days", named(/\bdays\b|\bage\b|^day$/, /^(?!.*\bp\d\d days$).*\d+ (plus )?days$/)],
  ["days", said(/^(median |mean )?days\b/i)],
  ["hours", named(/hours?\b/)],
  ["count", named(/\b(minutes|seconds|bytes)$/)],
  [
    "price",
    named(
      /\b(price|rate|cpc|cpm|bid)\b|\bunit (\w+ ){0,2}(cost|cogs|fees?|shipping|freight)\b|\b(cost|fee) per\b|\b(purchase|standard|latest|last|previous|prior|current) cost$/
    )
  ],
  ["count", said(/^(number of|how many|count of)/i)],
  ["units", named(/\b(warehouse|stock|inventory)\b.*\bbalance\b/)],
  ["money", named(MONEY_WORDS)],
  ["money", said(/^[\w' ]{0,30}\b(surcharges?|fees?|cost|spend|revenue|sales)\b/i)],
  ["units", ({ name, says }) => UNIT_WORDS.test(`${name} ${says.slice(0, 160)}`)]
];

const unitSaid = ({ name, says }: Said): Unit | undefined => {
  const plain = { name: name.toLowerCase().replaceAll("_", " "), says };
  return RULES.find(([, fits]) => fits(plain))?.[0];
};

/** `The share of … (0–100)` is written out of a hundred. */
const OF_A_HUNDRED = /\bpercent|\b0 ?(to|–|-) ?100\b/i;

/** A `target_pct, e.g. 0.28` is a fraction all the same, as is one that nothing is said of. */
const OF_ONE = /^$|\bfraction\b|\b0 ?(to|–|-) ?1\b|\be\.g\. 0?\.\d|[a-z)] \/ [a-z(]/i;

/** What a column holds. */
export function unitOf({ name, says }: Pick<Column, "name" | "says">): Unit {
  const unit = unitSaid({ name, says }) ?? "count";
  if (unit !== "share" && unit !== "percent") return unit;
  return OF_ONE.test(says) ? "share" : OF_A_HUNDRED.test(says) ? "percent" : unit;
}

/** Whether a name says by itself that it holds a number: `total_paid` does, `subject` does not. */
export const measures = (name: string): boolean => unitSaid({ name, says: "" }) !== undefined;

export const adds = (unit: Unit): unit is Adding =>
  /^(money|units|count|views|hours|people)$/.test(unit);

const LEVEL =
  /on ?hand|available|(sell|fulfill)able|\bstock\b|\binventory\b|balance|inbound|on (order|partial)|\bopen\b|backlog|reserved|safety|target|capacity|in transit|receiving|\bage \d+ (to|plus)\b/;

/** How much there is at one moment, such as stock: it adds up over things, never over days. */
export const isLevel = (name: string): boolean =>
  LEVEL.test(name.toLowerCase().replaceAll("_", " "));

// ---- the time a name tells of

const LENGTHS: Array<[unit: RegExp, days: number]> = [
  [/^(d|days?)$/, 1],
  [/^(w|wks?|weeks?)$/, 7],
  [/^(m|mo|months?)$/, 30]
];

/** Numbers of days people count over: another number at the end of a name is something else. */
const USUAL_SPANS = new Set([7, 14, 21, 28, 30, 45, 56, 60, 84, 90, 120, 180, 270, 360, 364, 365]);
const SPAN =
  /^(?!p\d\d_|.*_p\d\d_)(.*?)_?(?:last_|trailing_|past_|t)?(\d{1,3})_?(d|days?|w|wks?|weeks?|m|mo|months?)?$/;
/** `age_31_to_60_days` tells how old the units are. */
const RANGE = /\d+_(to_)?\d+(_[a-z]+)?$/;

/** The span of `units_30d`, in days, and `units`; no span when the name has none. */
export function spanOf(name: string): { stem: string; days?: number } {
  const lower = name.toLowerCase();
  if (RANGE.test(lower)) return { stem: lower };
  const [, before, count, unit] = lower.match(SPAN) ?? [];
  const length = LENGTHS.find(([says]) => says.test(unit ?? "d"))?.[1];
  const days = Number(count) * (length ?? 0);
  if (!before || !days || (unit === undefined && !USUAL_SPANS.has(days))) return { stem: lower };
  return { stem: before, days };
}

/** `Units sold over the last 28 days` → 28. */
export function daysSaid(says: string): number | undefined {
  const [, count, unit = ""] =
    says
      .toLowerCase()
      .match(
        /\b(?:last|past|trailing|over|previous) (?:the last )?(\d{1,3})[ -](days?|weeks?|months?)/
      ) ?? [];
  const length = LENGTHS.find(([word]) => word.test(unit))?.[1];
  return count && length ? Number(count) * length : undefined;
}

/** `name` without the words that `pattern` finds in it. */
const without = (name: string, pattern: RegExp): string =>
  name.replace(pattern, "_").replace(/^_|_$/g, "");

/** How long ago: so many days, or the stretch of the same length right before. */
export type Back = number | "before";

/** A year ago, on the same weekday. */
const YEAR = 364;
const EARLIER: Array<[word: RegExp, back: Back]> = [
  [/(^|_)(ly|last_year|prior_year|previous_year|year_ago)(_|$)/, YEAR],
  [/(^|_)(prior|previous|prev)(_|$)/, "before"],
  [/(^|_)recent(_|$)/, 0]
];

/** The name without the words that say how long ago, and how long ago it is. */
export function earlierIn(name: string): { stem: string; back: Back } {
  const [word, back] = EARLIER.find(([says]) => says.test(name)) ?? [];
  return word && back !== undefined ? { stem: without(name, word), back } : { stem: name, back: 0 };
}

const EACH_DAY = /(^|_)(daily|per_day|a_day)(_|$)|_day$/;

/** `daily_demand` tells of an amount on one day; `stem` is what it is an amount of. */
export function eachDayIn(name: string, says: string): { stem: string; found: boolean } {
  if (EACH_DAY.test(name)) return { stem: without(name, EACH_DAY), found: true };
  const found = EACH_DAY_SAID.test(says) || /\bdaily budget\b/i.test(says);
  // A rate of units each day is a rate of what sells, whatever it is called.
  return { stem: found && /(^|_)rate$/.test(name) ? "" : name, found };
}

/** `median_units` and `peak_units` tell of the same units, one above the other. */
const STATISTICS: Array<[word: RegExp, factor: number]> = [
  // The largest single order of a time is a good part of it.
  [/(^|_)top(_|$)/, 0.3],
  [/(^|_)min(_|$)/, 0.5],
  [/(^|_)p\d\d(_|$)/, 1.35],
  [/(^|_)(max|peak)(_|$)/, 1.8],
  [/(^|_)(median|avg|mean|typical|average)(_|$)/, 1]
];

/** The name without the statistic in it, and how the statistic stands to the usual value. */
export function statisticOf(name: string): { stem: string; factor: number; found: boolean } {
  const [word, factor = 1] = STATISTICS.find(([says]) => says.test(name)) ?? [];
  return { stem: word ? without(name, word) : name, factor, found: word !== undefined };
}
