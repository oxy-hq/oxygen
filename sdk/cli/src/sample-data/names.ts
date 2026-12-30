/** Names for made-up things: places, people, goods, the firms that sell them, and what people set up. */

import type { ThingKind } from "./things.js";

type Pairs = readonly [first: readonly string[], second: readonly string[]];

const PLACES: Pairs = [
  ["Oak", "Cedar", "Lake", "River", "North", "Stone", "Clear", "West"],
  ["Hill", "Park", "View", "Point", "Grove", "Street", "Bay", "Square", "Heights"]
];

/** No store is called like a town, or it would seem to be in another one. */
const TOWNS: Pairs = [
  ["New", "East", "Port", "Upper", "South", "Great"],
  ["Ashford", "Milton", "Hartwell", "Linden"]
];

const PEOPLE: Pairs = [
  ["Alex", "Jordan", "Sam", "Casey", "Morgan", "Riley", "Taylor", "Jamie"],
  ["Lee", "Rivera", "Chen", "Patel", "Garcia", "Brooks", "Kim", "Adams", "Lopez"]
];

/** What a shop and a kitchen both buy, whatever business it is. */
const GOODS: Pairs = [
  ["Classic", "Large", "Organic", "Small", "Premium", "Everyday", "House", "Fine"],
  ["Tea", "Olive Oil", "Mixing Bowl", "Rice", "Towels", "Honey", "Water Bottle", "Soap", "Pasta"]
];

const FIRMS: Pairs = [
  ["Northfield", "Cascade", "Summit", "Harbor", "Redwood", "Prairie", "Lakeside"],
  ["Supply", "Trading", "Foods", "Wholesale", "Goods"]
];

/** What people set up at work is called after when it is for: `Weekend campaign`, `Morning checklist`. */
const TIMES = ["Morning", "Weekend", "Spring", "Evening", "Holiday", "Summer"];

/** Number `at` of a list, from 0; the next time round with a number behind it. */
function inTurn(list: readonly string[], at: number, what = ""): string {
  const round = Math.floor(at / list.length);
  return `${list[at % list.length]}${what}${round ? ` ${round + 1}` : ""}`;
}

/** Two lists read against each other, so that no pair comes twice until all have come. */
function inPairs([first, second]: Pairs, number: number): string {
  const at = number - 1;
  const round = Math.floor(at / first.length);
  const pair = `${first[at % first.length]} ${second[(at * 5 + round) % second.length]}`;
  const again = Math.floor(at / (first.length * second.length));
  return again ? `${pair} ${again + 1}` : pair;
}

export const placeName = (number: number): string => inPairs(PLACES, number);
export const townName = (number: number): string => inPairs(TOWNS, number);
export const personName = (number: number): string => inPairs(PEOPLE, number);
export const productName = (number: number): string => inPairs(GOODS, number);
export const firmName = (number: number): string => inPairs(FIRMS, number);

/** What people type into a search box: the short names of goods first, then the whole ones. */
export const searchTerm = (number: number): string =>
  (GOODS[1][number - 1] ?? productName(number - GOODS[1].length)).toLowerCase();

/** `Net sales` of `net_sales`. */
export const asWords = (name: string): string => {
  const words = name.replaceAll("_", " ").trim();
  return words.charAt(0).toUpperCase() + words.slice(1);
};

const NAMED: Partial<Record<ThingKind, (number: number) => string>> = {
  place: placeName,
  firm: firmName,
  person: personName,
  thing: productName
};

/** The name of thing `number`; one with no names of its own is called after its column. */
export function nameOf(kind: ThingKind, number: number, column: string): string {
  const own = NAMED[kind];
  if (own) return own(number);
  const what = asWords(column.replace(/_?(name|title|label|description)$/, "") || "group");
  if (kind !== "campaign" && kind !== "other") return `${what} ${number}`;
  return inTurn(TIMES, number - 1, ` ${what.toLowerCase()}`);
}
