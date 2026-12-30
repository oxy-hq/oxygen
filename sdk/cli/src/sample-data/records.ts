/**
 * Records, such as orders: each was made on one day, and has got so far. Both
 * follow from its number alone, so every table that holds it says the same.
 */

import type { Calendar } from "./calendar.js";
import { below, fraction, seedOf, stir } from "./chance.js";
import type { Link } from "./row-shape.js";
import type { Things } from "./things.js";

/** Records come at least this often: a short list of them is from the last weeks. */
const DAYS_BETWEEN = 2.2;

/** The days between two records when `count` of them are spread over `span` days. */
const paceOf = (count: number, span: number): number =>
  Math.min(span / Math.max(count, 1), DAYS_BETWEEN);

/** The day record `number` was made: number 1 is the latest, and they come at an even pace. */
const recordDay = (number: number, count: number, { today, since }: Calendar): number =>
  today - Math.floor((number - 1) * paceOf(count, today - since));

/** About as many days as there is data for. The exact number does not matter here. */
const TWO_YEARS = 745;

/** The record of the kind `sort` that was made with number `number` of `beside`: an order and its payment. */
export function recordBeside(
  sort: string,
  [beside, number]: readonly [thing: string, number: number],
  things: Pick<Things, "count">
): number {
  const age = (number - 1) * paceOf(things.count(beside), TWO_YEARS);
  const count = things.count(sort);
  return Math.min(1 + Math.round(age / paceOf(count, TWO_YEARS)), count);
}

/** Where in what a row is about the record stands; -1 when it is about none. */
export const recordIn = (about: Link[], things: Things): number =>
  about.findIndex(({ thing }) => things.kind(thing) === "record");

/** The day of each combination that is about a record. */
export function recordDays(
  about: Link[],
  all: number[][],
  things: Things,
  calendar: Calendar
): Int32Array | undefined {
  const at = recordIn(about, things);
  if (at < 0) return undefined;
  const count = things.count((about[at] as Link).thing);
  return Int32Array.from(all, (one) => recordDay(one[at] as number, count, calendar));
}

/** Nothing of it has come, a part, or all of it. */
export type State = "none" | "part" | "all";

/** An order is open for some weeks at most, and nothing of it comes in the first days. */
export const OPEN_FOR = 75;
const NOTHING_FOR = 12;

/** How far a record that is `age` days old has got. */
export function stateOf(thing: string, number: number, age: number): State {
  if (age > OPEN_FOR) return "all";
  if (age < NOTHING_FOR) return "none";
  return fraction(stir(seedOf(`state|${thing}`), number)) < 0.7 ? "none" : "part";
}

/** Goods that move between firms take weeks and go by the case; a customer buys one or two. */
const IN_BULK = /(^|_)po(_|$)|purchase|supplier|vendor|transfer|work_order|production|shipment/;
export const inBulk = (record: string): boolean => IN_BULK.test(record);

/** The days a record usually takes from the order to the delivery: two weeks, or up to two months. */
export const leadDays = (record: string, number: number): number =>
  12 + below(50, stir(seedOf(`lead|${record}`), number));
