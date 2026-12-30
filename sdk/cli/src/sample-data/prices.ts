/**
 * What one unit of a thing is sold for, and what it costs to buy. Both follow
 * from the thing and the day, so the price of an item is the same in a list of
 * prices, in an order and in its sales.
 */

import { below, between, fraction, seedOf, stir } from "./chance.js";
import type { Column } from "./columns.js";
import { type Maker, type Making, seeds } from "./making.js";
import { cents, costOf, priceOf } from "./sizes.js";

/** What it usually costs to buy a thing, as a part of what it is sold for. */
export const COST = 0.32;

/** The parts of a price, by the first words that are in the name. */
const PARTS: Array<[name: RegExp, part: number]> = [
  [/fee|commission/, 0.13],
  [/shipping|freight|postage/, 0.11],
  [/cost|cogs|rate|purchase|bill|receipt|vendor|supplier/, COST],
  // What an ad costs for a click.
  [/(^|_)(cpc|bid)(_|$)/, 0.08]
];

/** A price holds for some months. */
const HOLDS_FOR = 75;
const THE_ONE_BEFORE = /(^|_)(previous|prior|prev|old|former|before|was|last_year)(_|$)/;

/** How far the price of a thing is from its usual one on `day`: half the time not at all. */
export function movedBy(thing: string, number: number, day: number): number {
  const seed = stir(seedOf(`price of ${thing}`), number);
  const its = stir(seed, Math.floor((day + below(HOLDS_FOR, seed)) / HOLDS_FOR));
  return fraction(its) < 0.5 ? 1 : between(0.94, 1.06, stir(its, 1));
}

/** The price in each row. A row without a day has the price of today. */
export function priceMaker(column: Column, making: Making): Maker<number> {
  const { shape, keys, everywhere } = making;
  const name = column.name.toLowerCase();
  const part = PARTS.find(([says]) => says.test(name))?.[1] ?? 1;
  const goods = [...shape.about, ...shape.links.values()].filter(
    ({ thing }) => everywhere.things.kind(thing) === "thing"
  );
  const item = goods.find(({ role }) => name.includes(role)) ?? goods[0];
  const items = item && keys.things.get(item.role);
  if (!item || !items) {
    const seed = seeds(making, column, "price");
    return (row) => cents(between(9, 15, seed(row)) * part);
  }
  const days = keys.days ?? keys.made;
  const back = THE_ONE_BEFORE.test(name) ? HOLDS_FOR : 0;
  return (row) => {
    const day = (days ? (days[row] as number) : everywhere.calendar.today) - back;
    const number = items[row] as number;
    const usual = part === COST ? costOf(item.thing, number) : priceOf(item.thing, number) * part;
    return cents(usual * movedBy(item.thing, number, day));
  };
}
