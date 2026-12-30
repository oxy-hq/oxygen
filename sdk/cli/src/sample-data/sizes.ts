/** How much things of each kind move in a day, and what one of them costs. */

import { between, fraction, type Seed, seedOf, sizeOf, stir } from "./chance.js";
import type { Adding } from "./measures.js";
import { inBulk } from "./records.js";
import type { ThingKind, Things } from "./things.js";

/** The units one thing of each kind moves in a day. A record, such as an order, has them once. */
const UNITS: Record<ThingKind | "all", number> = {
  place: 320,
  firm: 90,
  thing: 4,
  person: 30,
  group: 140,
  campaign: 14,
  record: 24,
  other: 20,
  all: 2600
};

/** What there is of anything else for each unit moved: fourteen dollars, and one order for every third. */
const FOR_A_UNIT: Record<Adding, number> = {
  money: 14,
  units: 1,
  count: 0.35,
  views: 180,
  hours: 0.2,
  // They do not come and go by the day: this many live there.
  people: 4
};

/** What is counted of firms is what they are sent: few orders, each of many cases. */
const FOR_A_UNIT_BOUGHT = 1 / 150;
const OF_PURCHASE = /(^|_)pos?(_|$)/;

const CASE = 12;

/** What one record, such as an order line, holds. Goods between firms go by the case; an order is one. */
export function perRecord(name: string, unit: Adding, record: string): number {
  if (unit === "units") return inBulk(record) ? 600 : 2;
  if (unit === "count") return OF_PURCHASE.test(name) ? 1 : 3;
  return UNITS.record * FOR_A_UNIT[unit];
}

/** Full cases, and never none. */
export const inCases = (value: number): number => Math.max(Math.round(value / CASE), 1) * CASE;

/** What is put aside for ads and for those who make them is little beside what a place sells. */
const PUT_ASIDE = /budget|fund$/;
const LITTLE = 0.0015;

/** What a row about these things moves in a day of `name`: as much as the smallest of them. */
export function perDay(name: string, unit: Adding, about: string[], things: Things): number {
  // An `amount` in a table about nothing is one of a bill, not all that the company moves.
  const kinds =
    about.length || name !== "amount" ? about.map((one) => things.kind(one)) : ["record" as const];
  const units = kinds.length ? Math.min(...kinds.map((kind) => UNITS[kind])) : UNITS.all;
  const isOfFirms = unit === "count" && (kinds.includes("firm") || OF_PURCHASE.test(name));
  const all = (isOfFirms ? FOR_A_UNIT_BOUGHT : FOR_A_UNIT[unit]) * units;
  return PUT_ASIDE.test(name) ? all * LITTLE : all;
}

/** How much one of the things moves beside the others of its kind. Stores are more alike than items. */
export function popularity(kind: ThingKind, thing: string, number: number): number {
  const size = sizeOf(stir(seedOf(`size|${thing}`), number));
  if (kind === "place") return Math.sqrt(Math.sqrt(size));
  return /^(thing|record|other)$/.test(kind) ? size : Math.sqrt(size);
}

/** The next whole number up or down, so that many small ones still add up to what they should. */
export const wholeOf = (value: number, seed: Seed): number => Math.floor(value + fraction(seed));

export const cents = (value: number): number => Math.round(value * 100) / 100;

/** The price of one unit of a thing, the same in every table. */
export const priceOf = (thing: string, number: number): number =>
  cents(
    between(9, 15, stir(seedOf(`price|${thing}`), number)) *
      sizeOf(stir(seedOf(`dear|${thing}`), number))
  );

/** What it costs to buy one, the same in every table as well: no two things earn alike. */
export const costOf = (thing: string, number: number): number =>
  priceOf(thing, number) * between(0.27, 0.37, stir(seedOf(`cost|${thing}`), number));
