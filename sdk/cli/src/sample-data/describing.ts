/** Numbers that describe one thing and never add up: a share, a rating, a number of days. */

import { below, between, fraction, type Seed, stir } from "./chance.js";
import type { Column } from "./columns.js";
import { type Maker, type Making, seeds } from "./making.js";
import { spanOf, statisticOf } from "./measures.js";
import { priceMaker } from "./prices.js";
import { PLACE } from "./row-grain.js";
import { cents } from "./sizes.js";

const round = (value: number, digits: number): number => {
  const steps = 10 ** digits;
  return Math.round(value * steps) / steps;
};

const DESCRIBES = {
  latitude: (seed: Seed) => round(between(33.6, 37.8, seed), 5),
  longitude: (seed: Seed) => round(between(-122, -117.4, seed), 5),
  share: (seed: Seed) => round(between(0.05, 0.4, seed), 3),
  percent: (seed: Seed) => round(between(5, 40, seed), 1),
  ratio: (seed: Seed) => round(between(1.1, 1.8, seed), 2),
  rank: (seed: Seed) => 1 + Math.floor(180 * fraction(seed) * fraction(stir(seed, 1))),
  few: (seed: Seed) => 1 + below(3, seed),
  seldom: (seed: Seed) => Math.max(below(12, seed) - 9, 0),
  sample: (seed: Seed) => 5 + below(30, seed),
  rating: (seed: Seed) => 5 - Math.floor(5 * fraction(seed) * fraction(stir(seed, 1))),
  score: (seed: Seed) => 100 - Math.floor(60 * fraction(seed) * fraction(stir(seed, 1))),
  wage: (seed: Seed) => cents(between(16.5, 23, seed)),
  pack: (seed: Seed) => [1, 1, 2, 6, 12, 24][below(6, seed)] as number,
  income: (seed: Seed) => 100 * Math.round(between(480, 1350, seed))
};
export type Describing = keyof typeof DESCRIBES;

/** How many days the numbers beside it cover: the same in every row. */
const COVERED =
  /^(window|metrics|planning_window|report|period|observed)_days$|^days_(recent|prior|covered|loaded|observed)$/;

function daysMaker(column: Column, making: Making): Maker<number> {
  const name = column.name.toLowerCase();
  if (COVERED.test(name)) return () => 30;
  const { stem: all, factor } = statisticOf(name);
  const { stem, days: window } = spanOf(all);
  const seed = seeds(making, column, `days|${stem}`);
  if (window) {
    // Few of the days it covers are meant, and those of the last 7 are among those of the last 30.
    return (row) => {
      const share = fraction(seed(row));
      return Math.floor(window * share * share * share);
    };
  }
  return (row) => Math.max(Math.round(between(6, 52, seed(row)) * factor), 1);
}

/** The number of the month or the year each row is about. */
function dateMaker(unit: "month" | "year", { keys, everywhere }: Making): Maker<number> {
  return (row) => {
    const date = new Date((keys.days?.[row] ?? everywhere.calendar.today) * 86_400_000);
    return unit === "month" ? date.getUTCMonth() + 1 : date.getUTCFullYear();
  };
}

/** The lines of an order are counted from 1, each order anew. */
function placesIn({ shape, keys, everywhere }: Making): Maker<number> | undefined {
  const record = shape.about.find(({ thing }) => everywhere.things.kind(thing) === "record");
  const its = record && keys.things.get(record.role);
  const soFar = new Map<number, number>();
  const places = its?.map((number) => {
    soFar.set(number, (soFar.get(number) ?? 0) + 1);
    return soFar.get(number) as number;
  });
  return places && ((row) => places[row] as number);
}

/** The number in each row of a column that holds no amount. */
export function describingMaker(
  column: Column,
  unit: Describing | "price" | "days" | "month" | "year",
  making: Making
): Maker<number> {
  if (unit === "price") return priceMaker(column, making);
  if (unit === "days") return daysMaker(column, making);
  if (unit === "month" || unit === "year") return dateMaker(unit, making);
  const places = PLACE.test(column.name) ? placesIn(making) : undefined;
  if (places) return places;
  // `rate_30d` and `rate_7d` are one rate, and `lat` is the latitude of the place in every table.
  const { stem } = statisticOf(column.name.toLowerCase().replace(/_?\d+/g, ""));
  const seed = seeds(making, column, /itude/.test(unit) ? unit : `${unit}|${stem}`);
  return (row) => DESCRIBES[unit](seed(row));
}
