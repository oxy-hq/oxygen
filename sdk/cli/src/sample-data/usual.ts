/** What each entry of a book has of an amount on a usual day, before any ups and downs. */

import { between, type Seed } from "./chance.js";
import type { Entries } from "./entries.js";
import type { Times } from "./follows.js";
import type { Adding } from "./measures.js";
import { COST, movedBy } from "./prices.js";
import type { Combination } from "./row-keys.js";
import type { Link } from "./row-shape.js";
import { cents, costOf, perDay, perRecord, popularity, priceOf } from "./sizes.js";

/** An amount as a book keeps it. */
export interface Kept {
  unit: Adding;
  /** How much there is, such as stock, and not how much was moved. */
  level: boolean;
  /** What the smallest table that has it is about: a believable size is known for one row of that. */
  top: Link[];
}

/** Beside the others of its kind, how much the things of `links` move. */
function weightOf(book: Entries, entry: Combination, links: Link[]): number {
  const { things } = book.everywhere;
  return links.reduce((weight, { role, thing }) => {
    const number = entry[book.partOf(role)] as number;
    return weight * popularity(things.kind(thing), thing, number);
  }, 1);
}

/** What is about one thing moves as much as that; what is about several moves by chance, too. */
function weightsOf(book: Entries): number[] {
  const { things } = book.everywhere;
  // How much an order holds of an item depends on the item, not on who places it.
  const what = book.record
    ? book.about.filter(({ thing }) => things.kind(thing) === "thing")
    : book.about;
  const beside = book.seeds("beside");
  return book.entries.map((entry, at) => {
    const weight = weightOf(book, entry, what);
    return book.about.length > 1 ? weight * between(0.5, 1.5, beside[at] as Seed) : weight;
  });
}

/**
 * A row of the smallest table that has the amount has a believable size; its
 * entries share it, the popular ones more.
 */
export function sized(book: Entries, name: string, { unit, top }: Kept): Float64Array {
  const weights = Float64Array.from(weightsOf(book));
  if (book.record) {
    const scale = perRecord(name, unit, book.record.thing);
    return weights.map((weight) => scale * weight);
  }
  const scale = perDay(
    name,
    unit,
    top.map(({ thing }) => thing),
    book.everywhere.things
  );
  const { keys, of } = book.groups(top);
  const sums = new Float64Array(keys.length);
  weights.forEach((weight, entry) => {
    sums[of[entry] as number] = (sums[of[entry] as number] as number) + weight;
  });
  return weights.map((weight, entry) => {
    const size = weightOf(book, book.entries[entry] as Combination, top);
    return (scale * size * weight) / (sums[of[entry] as number] as number);
  });
}

/** How much of each entry has come: all of an old order, nothing of most new ones. */
const come = (book: Entries): Float64Array =>
  Float64Array.from(book.seeds("come"), (seed, entry) => {
    return { none: 0, part: between(0.2, 0.8, seed), all: 1 }[book.stateOf(entry)];
  });

/** What a unit of each entry is sold for, or costs to buy: on the day of its record, or as usual. */
function pricesOf(book: Entries, seeds: Seed[], isCost: boolean): Float64Array {
  const at = book.partOfKind(/^thing$/);
  const { thing } = book.about[at] ?? { thing: "" };
  return Float64Array.from(book.entries, (entry, one) => {
    if (at < 0) return cents(between(12, 19, seeds[one] as Seed) * (isCost ? COST : 1));
    const number = entry[at] as number;
    const day = book.days?.[one];
    const move = day === undefined ? 1 : movedBy(thing, number, day);
    return cents((isCost ? costOf : priceOf)(thing, number) * move);
  });
}

/** How much of another amount each entry has of `name`: a share of it, or its price. */
export function sharesOf(book: Entries, name: string, times: Times): Float64Array {
  if (times === "come") return come(book);
  if (times === "to come") return come(book).map((part) => 1 - part);
  const seeds = book.seeds(`part|${name}`);
  if (Array.isArray(times)) return Float64Array.from(seeds, (seed) => between(...times, seed));
  return pricesOf(book, seeds, times === "cost");
}
