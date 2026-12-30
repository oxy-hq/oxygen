/**
 * The things a data model is about: items, suppliers, stores, orders.
 *
 * A thing here is only a number from 1 up to how many there are; its name, its
 * code and everything else about it follow from that number. So item 7 is the
 * same item in every table that has a column naming items, and its supplier is
 * the same supplier in all of them.
 */

import { Belonging } from "./belonging.js";

export type ThingKind =
  "place" | "firm" | "thing" | "person" | "group" | "campaign" | "record" | "other";

/** Matches `words` where they stand as words of their own: `part` is not in `department`. */
const whole = (words: string): RegExp => new RegExp(`(^|_)(${words})(e?s)?(_|$)`);

/** What the words of a name say the thing is, and how many of them a small business has. */
const KINDS: Array<[words: RegExp, kind: ThingKind, count: number]> = [
  // People search for goods by name, and for each sort of them.
  [/^search_term$/, "other", 74],
  // The category of an item is no item.
  [/(category|department|group|class|type)$/, "group", 10],
  // Orders to suppliers are few; what customers do is counted in thousands.
  [/purchase_?order|(^|_)pos?(_|$)|supplier_order/, "record", 360],
  [/restaurant|store|location|warehouse|branch|region|market|venue/, "place", 12],
  [whole("site|city|shop"), "place", 12],
  [/vendor|supplier|customer|client|company|brand|manufacturer|partner/, "firm", 14],
  [/item|sku|product|listing|ingredient|asin/, "thing", 60],
  [whole("part|kit|menu|good|s?upc|ean|gtin|barcode"), "thing", 60],
  [/employee|person|people|member|staff|contact/, "person", 40],
  [whole("user|crew|agent|assignee|manager|owner|author|driver|technician"), "person", 40],
  [/ed_by$/, "person", 40],
  [/account|category|department|channel|platform/, "group", 10],
  [whole("class|group|type"), "group", 10],
  [/campaign/, "campaign", 30],
  // A campaign has some of each.
  [/keyword|targeting/, "campaign", 80],
  [whole("ad|target"), "campaign", 80],
  [/order|invoice|transaction|payment|receipt|transfer|shipment|adjust|review/, "record", 2400],
  [whole("line|entry|bill|event|shift|ticket|check|purchase|expense|deposit"), "record", 2400]
];

const OTHER: { kind: ThingKind; count: number } = { kind: "other", count: 40 };

export function kindOf(name: string): { kind: ThingKind; count: number } {
  const found = KINDS.find(([words]) => words.test(name.toLowerCase()));
  return found ? { kind: found[1], count: found[2] } : OTHER;
}

/**
 * Column names any table may have: they name a thing only within their own
 * table. So do the keys that a loader gives to every row it copies, such as
 * `_dlt_id` and `_dlt_parent_id`.
 */
export const GENERIC =
  /^(id|guid|uuid|key|_(\w+_)?(id|guid|uuid|key)|code|number|type|kind|status|date|source|((short|display|full|long|legal|nick)_?)?(name|title))$/;

/** `city` of `address__city`: a copied source system often leaves its groups in the names. */
export const plainName = (column: string): string =>
  column.toLowerCase().replace(/^.*[a-z]__(?=[a-z])/, "");

/** `item` of `item_number`: what the column names, without the way it names it. */
export function stemOf(column: string): string {
  const name = plainName(column);
  return name.replace(/(^|_)(id|ids|number|num|no|code|key|sku|name|title|guid|uuid)$/, "") || name;
}

/** `shop_sku` of `shop_sku_uk_web`: the code it has in one country and channel is of the same sort. */
export const sortOfCode = (column: string): string =>
  column.replace(/_(asin|sku)(s|(_[a-z]{2,3})+)$/, "_$1");

export const SEARCH_TERM = "search_term";
/** The first, the second and so on within something larger. */
export const PLACE_WITHIN = "place within";

/** What a column names by its name alone: `thing`, or what the column is called. */
const SPEAKING: Array<[column: RegExp, thing?: string]> = [
  // What the trade calls an item by, whoever sells it.
  [/^(s?upc|asin|sku|ean|gtin|isbn|barcode)(_(code|id|no|number))?$/],
  // What somebody types into a search box goes by many names.
  [/^((customer_)?search_(term|query|phrase)|(search_)?keyword)(_text)?$/, SEARCH_TERM]
];

/** The thing that a column names by its name alone; `undefined` for most columns. */
export function namedAlone(column: string): string | undefined {
  const name = column.toLowerCase();
  const found = SPEAKING.find(([says]) => says.test(name));
  return found && (found[1] ?? name);
}

/** `category` of `categories`, `item` of `items`. */
export const singular = (word: string): string =>
  word.replace(/ies$/, "y").replace(/([^s])s$/, "$1");

/** An entity of a view, by the columns its key reads. */
export interface Named {
  thing: string;
  primary: boolean;
  columns: string[];
}

interface Thing {
  kind: ThingKind;
  count: number;
  /** The columns that hold its key. */
  keys: Set<string>;
}

export class Things extends Belonging {
  private readonly all = new Map<string, Thing>();
  /** Key column → the things it was seen to name, and how often. */
  private readonly byColumn = new Map<string, Map<string, number>>();

  constructor(tables: Iterable<Named[]> = []) {
    super();
    for (const named of tables) this.learn(named);
  }

  /** Takes in the things one table names. */
  learn(named: Named[]): void {
    for (const { thing, columns, primary } of named) {
      const [only] = columns;
      if (!only || columns.length > 1) continue;
      this.meet(thing, only);
      if (!GENERIC.test(only)) this.names(only, thing, primary ? 3 : 1);
    }
    const own = named.find(({ primary, columns }) => primary && columns.length === 1);
    if (!own) return;
    for (const { thing, columns, primary } of named) {
      if (!primary && columns.length === 1) this.follows(own.thing, thing);
    }
  }

  /** The thing by this name, told from `column`, which holds its key. */
  private meet(name: string, column: string): void {
    const known = this.all.get(name);
    const byColumn = kindOf((namedAlone(column) ?? column).replace(GENERIC, ""));
    const said = byColumn.kind === "other" ? kindOf(name) : byColumn;
    const thing = known ?? { ...said, keys: new Set() };
    thing.keys.add(column);
    this.all.set(name, thing);
  }

  /**
   * The thing by this name, at most `most` of them, when there is none yet.
   * What it is follows from its name alone, whoever adds it first.
   */
  add(name: string, most = Number.POSITIVE_INFINITY): void {
    if (this.all.has(name)) return;
    const { kind, count } = kindOf(name);
    this.all.set(name, { kind, count: Math.min(count, most), keys: new Set() });
  }

  /** A thing that is one of `count` words, all of them a kind of `sort`. */
  addWords(name: string, count: number, sort: string): void {
    if (!this.all.has(name)) this.all.set(name, { ...kindOf(sort), count, keys: new Set() });
  }

  count(name: string): number {
    return this.all.get(name)?.count ?? OTHER.count;
  }

  kind(name: string): ThingKind {
    return this.all.get(name)?.kind ?? OTHER.kind;
  }

  /** The place of a thing in the order codes were given out: the latest order has the highest. */
  turnOf(name: string, number: number): number {
    return this.kind(name) === "record" ? Math.max(this.count(name) - number + 1, 1) : number;
  }

  keysOf(name: string): string[] {
    return [...(this.all.get(name)?.keys ?? [])];
  }

  /** A column of this name points at `thing`, seen `weight` times. */
  names(column: string, thing: string, weight = 1): void {
    const seen = this.byColumn.get(column) ?? new Map<string, number>();
    seen.set(thing, (seen.get(thing) ?? 0) + weight);
    this.byColumn.set(column, seen);
  }

  /** `itemid` of a source system is what the model calls `item_number`, and names the same thing. */
  sameAs(column: string, called: string): void {
    const thing = this.named(called);
    if (thing && !GENERIC.test(column) && !this.byColumn.has(column)) this.names(column, thing);
  }

  /** A UPC names an item, and a keyword what people search for, also where nothing else says so. */
  speaks(column: string): void {
    const thing = namedAlone(column);
    if (!thing || this.byColumn.has(column)) return;
    this.add(thing);
    this.names(column, thing);
  }

  /**
   * The thing a column of this name points at, one of `near` when it may be
   * several. A column that is only called `name` names what its own table is
   * about, or nothing.
   */
  named(column: string, near: readonly string[] = []): string | undefined {
    const all = [...(this.byColumn.get(column) ?? [])];
    const seen = GENERIC.test(column) ? all.filter(([thing]) => near.includes(thing)) : all;
    seen.sort(([a, x], [b, y]) => Number(near.includes(b)) - Number(near.includes(a)) || y - x);
    return seen[0]?.[0];
  }

  columnsNaming(): string[] {
    return [...this.byColumn.keys()];
  }
}
