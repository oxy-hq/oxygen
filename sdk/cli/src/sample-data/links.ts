/** Which columns of a table name a thing, and which one: an item, a store, an order. */

import type { Column } from "./columns.js";
import { hasName, plainly } from "./owners.js";
import type { Described, Known, Link, RowShape } from "./row-shape.js";
import { type Named, sortOfCode, stemOf, type Things } from "./things.js";
import { ownList } from "./words.js";

const NO_THING = /^(date|datetime|boolean|month|dayNumber|dayText|list)$/;

/** `store_map`, `vendor_mapping`: a table that says what each thing is called in another system. */
export const isMap = ({ name, view }: Described): boolean =>
  /(^|_)(map|mapping)$/.test((view?.name ?? name).toLowerCase());

/** Words for one and the same: a table with a `location_id` and a `store` names one place. */
const SAME_THING = [/^(store|restaurant|location|shop|branch)$/, /^(vendor|supplier)$/];
/** `product_title` is what the one item of the table is called. A product's number may be another's. */
const NAMES_ITEM = /^(item|product)_(name|title)$/;
const ITEMS = [/^(item|product|sku)$/];

const NAMES_IT = /(^|_)(name|title|number|no|code|label|description)$/;
const IS_KEY = /_(id|key)$/;

const lastWord = (name: string): string => name.split("_").at(-1) as string;

/** What the table's things are called. A key made of a store and a month is called like neither. */
const callsIn = ({ thing, columns }: Named): string[] => [
  lastWord(thing),
  ...(columns.length === 1 ? columns.map(stemOf) : [])
];

function sameThing(column: Column, table: Described): string | undefined {
  // The `books_store_name` of a map is the same store by its other name.
  const mapped = isMap(table);
  const stem = mapped ? lastWord(stemOf(column.name)) : stemOf(column.name);
  const all = NAMES_ITEM.test(column.name) ? ITEMS : SAME_THING.filter((one) => one.test(stem));
  // The order of a supplier is no supplier: the last word says what a thing is.
  // Nor does it name what it is only a part of the key of: a company's `store`, by its company.
  const near = table.named.filter(
    ({ columns, primary }) =>
      !(mapped && primary && table.named.length > 1) &&
      !(columns.length > 1 && columns.includes(column.name))
  );
  const [alike = []] = all
    .map((words) => near.filter((one) => callsIn(one).some((word) => words.test(word))))
    .filter((found) => found.length);
  const [thing, ...others] = new Set(alike.map((one) => one.thing));
  return others.length ? undefined : thing;
}

/** `cost_item`, when the model says it is "the item whose cost …". */
const SAYS_ITEM = /^(the|an?) (\w+ )?item\b/i;

/**
 * Another one of a sort that the model knows, which the end of its name says:
 * `bought_asin`, `last_order_number`, and `shop_sku_uk_web` of one country and channel.
 */
function otherOne({ name, says }: Column, things: Things): Link | undefined {
  // The name of another product follows its code, which stands beside it.
  if (/_(name|title)$/.test(name)) return undefined;
  const sort = sortOfCode(name);
  const words = (SAYS_ITEM.test(says) ? sort.replace(/_item$/, "$&_number") : sort).split("_");
  for (let at = 1; at < words.length; at++) {
    const thing = things.named(words.slice(at).join("_"));
    if (thing) return { thing, role: `${thing}:${words.slice(0, at).join("_")}` };
  }
  return undefined;
}

/** `Item number of a set`, `The SKU of the part`. */
const SAYS_CODE = /^(?:\w+(?:'s)? ){0,2}?(sku|asin|upc|\w+ (?:number|code|id)) of /i;

/** What the model calls the code that a column is said to hold, when that names a thing: `item_number`. */
export function codeSaid({ says }: Column, things: Things): string | undefined {
  const code = says.match(SAYS_CODE)?.[1]?.toLowerCase().replace(" ", "_");
  return code && things.named(code) ? code : undefined;
}

function linkOf(column: Column, named: Named[], things: Things): Link | undefined {
  if (NO_THING.test(column.kind)) return undefined;
  const near = named.map(({ thing }) => thing);
  const thing = things.named(column.name, near);
  const codeLike = column.kind !== "number" || /(id|number|key)$/.test(column.name);
  if (thing && codeLike) return { thing, role: thing };
  if (column.kind !== "text") return undefined;
  const said = things.named(codeSaid(column, things) ?? "");
  return said ? { thing: said, role: `${said}:${stemOf(column.name)}` } : otherOne(column, things);
}

/**
 * `location_name` and `location` beside `location_id`, and `po_number` beside
 * the key of a purchase order: both name one thing.
 */
function besideKey(column: Column, links: ReadonlyMap<string, Link>): Link | undefined {
  if (column.kind !== "text" || IS_KEY.test(column.name)) return undefined;
  const stem = plainly(stemOf(column.name));
  if (!NAMES_IT.test(column.name) && stem !== column.name) return undefined;
  const same = [...links].filter(([key]) => IS_KEY.test(key) && plainly(stemOf(key)) === stem);
  const roles = new Set(same.map(([, { role }]) => role));
  return roles.size === 1 ? same[0]?.[1] : undefined;
}

/** `name` in a table about one thing is what that thing is called. */
function ownName({ name }: Column, [own, ...more]: Link[], things: Things): Link | undefined {
  const isBare = /^((display|full)_?)?(name|title)$/.test(name);
  return isBare && own && !more.length && hasName(own.thing, things) ? own : undefined;
}

/** Names of a thing whose key is in the same table follow that key. */
export function nameByKey(table: Described, { links, about }: RowShape, known: Known): void {
  for (const column of table.columns.values()) {
    const link = besideKey(column, links) ?? ownName(column, about, known.things);
    if (!link || link.words) continue;
    const own = links.get(column.name);
    if (own?.words || (!own && ownList(column, known.names))) continue;
    links.set(column.name, link);
  }
}

/**
 * The column that holds the key of a thing. What only SQL tells of is one of its few words where it
 * has such, `search` or `social`, and no thing of the model.
 */
function keyIn({ columns: keys }: Named, table: Described, known: Known): Column | undefined {
  const key = keys.length === 1 ? table.columns.get(keys[0] as string) : undefined;
  return key && (table.view || !ownList(key, known.names)) ? key : undefined;
}

/** Column → the thing it names, for every column that names one. */
export function linksOf(table: Described, known: Known): Map<string, Link> {
  const { columns, named } = table;
  const links = new Map<string, Link>();
  for (const one of named) {
    const key = keyIn(one, table, known);
    if (key) links.set(key.name, { thing: one.thing, role: one.thing });
  }
  for (const column of columns.values()) {
    if (links.has(column.name)) continue;
    const same = column.kind === "text" ? sameThing(column, table) : undefined;
    const link = same ? { thing: same, role: same } : linkOf(column, named, known.things);
    if (link && (same || !ownList(column, known.names))) links.set(column.name, link);
  }
  return links;
}
