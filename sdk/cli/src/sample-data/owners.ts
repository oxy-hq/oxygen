/**
 * What a column tells of. On the line of an order, `item_type` is the item's,
 * the same on every line and in every table that has it; the status and the
 * dates are the order's, the same on all of its lines.
 */

import type { Column } from "./columns.js";
import type { Link, RowShape } from "./row-shape.js";
import { PLACE_WITHIN, singular, stemOf, type Things } from "./things.js";

/** Other words for one and the same. */
const SAME: string[][] = [
  ["supplier", "vendor"],
  ["store", "location", "restaurant", "shop", "branch"],
  ["item", "sku", "product"]
];

/** A purchase order is a `po`: `order` alone is what a customer places. */
export const plainly = (name: string): string =>
  name.replace(/(purchase|supplier)_?order/g, "po").replace(/(^|_)pos(_|$)/g, "$1po$2");

const lastWord = (name: string): string => singular(plainly(name).split("_").at(-1) as string);

const withSame = (words: string[]): Set<string> => {
  const more = SAME.filter((same) => same.some((word) => words.includes(word)));
  return new Set([...words, ...more.flat()]);
};

/** What a thing is called: by its own name, by its keys, and by other words for the same. */
function callsOf(thing: string, things: Things): Set<string> {
  const keys = things.keysOf(thing).map((key) => lastWord(stemOf(key)));
  return withSame([lastWord(thing), ...keys]);
}

/** A place, a firm, a person and a product have a name; an order has a number. */
export const hasName = (thing: string, things: Things): boolean =>
  /^(place|firm|thing|person)$/.test(things.kind(thing));

/** Is `name` another word for a `thing` that has a name, as `store` is for a restaurant? */
export const isWordFor = (name: string, thing: string, things: Things): boolean =>
  hasName(thing, things) && callsOf(thing, things).has(name);

/** Words any column may have, which name no thing. */
const NO_NAME = /^(id|key|name|type|date|row|line|day|month|week|total|own|raw|is|has|in|on|of)$/;

/** The words that name what `link` is in this table: `destination` of `destination_location_id`. */
function wordsFor(link: Link, shape: RowShape, things: Things): Set<string> {
  const words = callsOf(link.thing, things);
  for (const [column, { role }] of shape.links) {
    if (role !== link.role) continue;
    for (const word of plainly(stemOf(column)).split("_")) words.add(singular(word));
  }
  return new Set([...words].filter((word) => !NO_NAME.test(word)));
}

/** What goods are like. On the line of an order all of this is said of the item. */
const OF_GOODS =
  /^(description|brand|category|pack(_size)?|size|colou?r|material|weight|unit|uom)$/;

/** `True when the clicked product is ours.` */
const WHETHER = /^true (?:when|if|where|for) ([^.;]*)/;

interface Named {
  role: string;
  /** What it is called in this table. */
  words: Set<string>;
}

/**
 * The roles a column tells of: the one its name speaks of first, or the only
 * one its description does; else the record the row is a part of, or all.
 */
export function rolesOf(column: Column, shape: RowShape, things: Things): string[] {
  const all = shape.about.map(({ role }) => role);
  const links = new Map([...shape.about, ...shape.links.values()].map((link) => [link.role, link]));
  // The first of three is no thing: `click_share_rank` does not say whose the clicks are.
  const named = [...links.values()]
    .filter(({ thing }) => thing !== PLACE_WITHIN)
    .map((link): Named => ({ role: link.role, words: wordsFor(link, shape, things) }));
  const calledSo = (word: string): string[] =>
    named.filter(({ words }) => words.has(singular(word))).map(({ role }) => role);
  for (const word of plainly(column.name.toLowerCase()).split("_")) {
    const found = calledSo(word);
    // Two things of one name, such as an item and its part, say nothing.
    if (found.length) return found.length === 1 ? found : all;
  }
  const [, whether = ""] = column.says.toLowerCase().match(WHETHER) ?? [];
  const said = new Set(whether.split(/\W+/).flatMap(calledSo));
  if (said.size === 1) return [...said];
  const goods = [...links.values()].filter(({ thing }) => things.kind(thing) === "thing");
  if (goods.length === 1 && OF_GOODS.test(column.name)) return goods.map(({ role }) => role);
  const record = shape.about.find(({ thing }) => things.kind(thing) === "record");
  return record && all.length > 1 ? [record.role] : all;
}
