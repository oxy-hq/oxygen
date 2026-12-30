/** What each entry of a book has of an amount on every day: the usual, with its ups and downs. */

import { dayFactor } from "./calendar.js";
import { below, between, fraction, type Seed, stir } from "./chance.js";
import type { Entries } from "./entries.js";
import type { Adding } from "./measures.js";
import { inBulk } from "./records.js";
import { cents, inCases, wholeOf } from "./sizes.js";

/** An amount, and what a usual day has of it or what each day has of the amount it follows from. */
export interface From {
  name: string;
  unit: Adding;
  cells: Float64Array;
}

const roundIn = (book: Entries, unit: Adding): ((value: number, seed: Seed) => number) => {
  if (unit === "money" || unit === "hours") return cents;
  const record = book.record?.thing;
  if (!record || unit !== "units") return wholeOf;
  return inBulk(record) ? inCases : (value) => Math.max(Math.round(value), 1);
};

/** Ups and downs of the usual amount: over the week, and by chance. */
export function moved(book: Entries, { name, unit, cells: usual }: From): Float64Array {
  const { span, ofRecords } = book;
  const { calendar } = book.everywhere;
  const cells = new Float64Array(book.entries.length * span);
  const round = roundIn(book, unit);
  const wave = Float64Array.from({ length: span }, (_, at) =>
    ofRecords ? 1 : dayFactor(calendar.since + at, calendar)
  );
  book.seeds(`amount|${name}`).forEach((seed, entry) => {
    for (let at = 0; at < span; at++) {
      const day = calendar.since + at;
      const today = stir(seed, day);
      const amount = (usual[entry] as number) * (wave[at] as number) * between(0.6, 1.4, today);
      cells[entry * span + at] = round(amount, stir(today, 1));
    }
  });
  return cells;
}

/** One thing in so many runs out before each delivery, and has run out today. */
const OUT_IN = 12;

/** Which part of a full stock is left: it runs down as it is sold and jumps with the next delivery. */
function leftOn(seed: Seed, today: number): (day: number) => number {
  const cycle = 20 + below(30, stir(seed, 3));
  const isOut = below(OUT_IN, stir(seed, 2)) === 0;
  const latest = today - (isOut ? cycle - 1 : below(cycle, stir(seed, 5)));
  return (day) => {
    const since = (((day - latest) % cycle) + cycle) % cycle;
    return Math.max(1.15 - ((isOut ? 1.4 : 1) * since) / cycle, 0);
  };
}

/** For how many days a delivery is enough: a few weeks for most things, months for some. */
const COVER = { least: 14, more: 130 };

/** How much there is on each day. */
export function stocked(book: Entries, { name, unit, cells: usual }: From): Float64Array {
  const { span, ofRecords } = book;
  const { since, today } = book.everywhere.calendar;
  const cells = new Float64Array(book.entries.length * span);
  const isSteady = ofRecords || /safety|target|capacity|budget/.test(name);
  book.seeds(`level|${name}`).forEach((seed, entry) => {
    const share = fraction(stir(seed, 4));
    const cover = ofRecords ? 1 : COVER.least + COVER.more * share * share;
    const left = isSteady ? () => 0.6 : leftOn(seed, today);
    for (let at = 0; at < span; at++) {
      const amount = (usual[entry] as number) * cover * left(since + at);
      cells[entry * span + at] = unit === "money" ? cents(amount) : Math.round(amount);
    }
  });
  return cells;
}

/** An amount that follows from another one, entry by entry and day by day: each has its share of that. */
export function followed(
  book: Entries,
  { name, unit, cells: base }: From,
  shares: Float64Array,
  exact: boolean
): Float64Array {
  const { span } = book;
  const cells = new Float64Array(base.length);
  const round = exact ? Math.round : roundIn(book, unit);
  book.seeds(`rest|${name}`).forEach((seed, entry) => {
    for (let at = entry * span; at < (entry + 1) * span; at++) {
      const amount = (base[at] as number) * (shares[entry] as number);
      cells[at] = amount && round(amount, stir(seed, at));
    }
  });
  return cells;
}
