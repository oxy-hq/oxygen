/** Which codes in one row are of one product: its SKU, its ASIN, the item of the books behind it. */

import type { Making } from "./making.js";
import type { Link, RowShape } from "./row-shape.js";
import type { Things } from "./things.js";

/** What another product is to the one of a row: a part of it, or what takes its place. */
const ANOTHER =
  /(^|[_:])(part|component|ingredient|kit|bundle|assembly|substitute\w*|replac\w+|alternat\w+|related|similar|target\w*|click\w*|purchased|bought|competitor|rival|prev(ious)?|next|other|old|new|from|to)(_|$)/;

/** Whether `substitute_sku` and the like: a product, but never the one that its row is about. */
export const isAnother = (name: string): boolean => ANOTHER.test(name.toLowerCase());

/** `asin`, `listing_sku`: what the trade gives to each product it sells, and not to what is in it. */
const CODE_OF_TRADE = /(^|_)(s?upc|asin|sku|ean|gtin|isbn|barcode)(_(code|id|no|number|raw))?$/;

const isGoods = (name: string, things: Things): boolean =>
  things.kind(name) === "thing" && !isAnother(name);

/** Whether both are goods, as many of the one as of the other. */
const areGoods = (a: string, b: string, things: Things): boolean =>
  isGoods(a, things) && isGoods(b, things) && things.count(a) === things.count(b);

/**
 * Whether two sorts of goods in one row are one product with two codes: a SKU
 * and an ASIN are, a dish and an ingredient of it are not.
 */
export function areOneProduct(a: string, b: string, things: Things): boolean {
  const hasCode = (name: string): boolean =>
    [name, ...things.keysOf(name)].some((key) => CODE_OF_TRADE.test(key));
  return areGoods(a, b, things) && (hasCode(a) || hasCode(b));
}

/**
 * The number of the product that a column called `name` tells of in each row: the
 * row's own, or the other one it points at. `undefined` where the row has none.
 */
export function oneProductOf(
  name: string,
  { shape, keys, everywhere }: Making
): Int32Array | undefined {
  const { things } = everywhere;
  const [first, ...others] = [...shape.about, ...shape.links.values()].filter(
    ({ thing, role }) => things.kind(thing) === "thing" && isAnother(role) === isAnother(name)
  );
  if (!first) return undefined;
  const isOne = others.every(
    ({ thing, role }) => role === first.role || areOneProduct(thing, first.thing, things)
  );
  return isOne ? keys.things.get(first.role) : undefined;
}

/**
 * An item and its listing go together one for one, where there are as many of
 * both, and so do all the codes of one product, whatever else a row is about.
 * `known`: the links of the row whose things are chosen already.
 */
export function counterpart(
  link: Link,
  { about }: RowShape,
  known: Iterable<Link>,
  things: Things
): Link | undefined {
  if (isAnother(link.role)) return undefined;
  const [own, ...more] = about.filter(({ thing }) => things.kind(thing) === "thing");
  if (own && !more.length && areGoods(own.thing, link.thing, things)) return own;
  return [...known].find(
    ({ thing, role }) => !isAnother(role) && areOneProduct(thing, link.thing, things)
  );
}
