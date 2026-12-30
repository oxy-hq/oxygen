/**
 * Which rows a table has, before any value: the things and the day each row
 * is about, and the other things it points at.
 */

import { type Calendar, daysWithData, startOf } from "./calendar.js";
import { below, fraction, type Seed, seedOf, stir } from "./chance.js";
import { areOneProduct, counterpart } from "./products.js";
import { recordBeside, recordDays } from "./records.js";
import type { Link, RowShape } from "./row-shape.js";
import type { Things } from "./things.js";

/** One combination of things: a number for each part of what a row is about. */
export type Combination = number[];

export interface RowKeys {
  count: number;
  /** What the rows are about, once each: with days, every one of them comes again on each day. */
  about: Combination[];
  /** By role: the number of the thing each row names, from 1. */
  things: Map<string, Int32Array>;
  /** The day each row is about; absent when the table has none. */
  days?: Int32Array;
  /** Of which kind each row is; absent when the table has only one. */
  kind?: Int32Array;
  /** The day the record of each row was made; absent when the rows are about no record. */
  made?: Int32Array;
}

// ---- which things come together

/** As many things of one sort as a table names together with others; records are all there. */
const MOST_LEADS = 400;

/** The things `link` may be beside those already chosen: a supplier's order holds its own items. */
function candidates(
  link: Link,
  chosen: ReadonlyMap<string, number>,
  things: Things
): readonly number[] | undefined {
  for (const parent of things.parentNames(link.thing)) {
    for (const [thing, number] of chosen) {
      const its = thing === parent ? number : things.parentsOf(thing, parent)?.[number];
      const found = its ? things.childrenOf(parent, link.thing, its) : [];
      if (found.length) return found;
    }
  }
  return undefined;
}

/** What always belongs to one other thing, whoever sells it and wherever it is: an ad to its campaign. */
const HAS_ONE = /^(record|campaign)$/;

/** What a thing already chosen belongs to: an order has one supplier, an item a usual one. */
function belongsTo(
  link: Link,
  chosen: ReadonlyMap<string, number>,
  things: Things,
  strictly: boolean
): number | undefined {
  for (const [thing, number] of chosen) {
    if (strictly && !HAS_ONE.test(things.kind(thing))) continue;
    const parent = things.parentsOf(thing, link.thing)?.[number];
    if (parent) return parent;
  }
  return undefined;
}

/** One line in eight is about something bought elsewhere than usual. */
const ELSEWHERE = 1 / 8;

/**
 * One thing in six is made of others, such as a kit, and is never a part
 * itself: a page that follows what is made of what must come to an end.
 */
const wholesOf = (thing: string, things: Things): number => Math.ceil(things.count(thing) / 6);

/** The `turn`-th part of a whole of the same sort: another one each time. */
function partOf(whole: number, turn: number, thing: string, things: Things): number {
  const wholes = wholesOf(thing, things);
  const parts = things.count(thing) - wholes;
  return wholes + 1 + ((below(parts, stir(seedOf("part of"), whole)) + turn * 7) % parts);
}

const recordAmong = (chosen: ReadonlyMap<string, number>, things: Things) =>
  [...chosen].find(([thing]) => things.kind(thing) === "record");

/** The `turn`-th companion of the things chosen: the one they belong to first, then others by chance. */
function companion(
  link: Link,
  turn: number,
  chosen: ReadonlyMap<string, number>,
  things: Things
): number {
  const whole = chosen.get(link.thing);
  if (whole !== undefined) return partOf(whole, turn, link.thing, things);
  const product = [...chosen].find(([thing]) => areOneProduct(thing, link.thing, things));
  if (product) return product[1];
  const parent = belongsTo(link, chosen, things, turn > 0);
  if (parent) return parent;
  const count = things.count(link.thing);
  let seed: Seed = seedOf(`beside|${link.role}`);
  for (const number of chosen.values()) seed = stir(seed, number);
  const record = things.kind(link.thing) === "record" && recordAmong(chosen, things);
  if (record) return recordBeside(link.thing, record, things);
  if (count <= 6) return 1 + ((below(count, seed) + turn) % count);
  const at = stir(seed, turn);
  const isElsewhere = things.kind(link.thing) === "thing" && fraction(stir(at, 1)) < ELSEWHERE;
  const among = isElsewhere ? undefined : candidates(link, chosen, things);
  return among ? (among[below(among.length, at)] as number) : 1 + below(count, at);
}

/** How often one leading thing appears: with every one of a short list, else one to three times. */
function turnsFor([first, ...others]: Link[], lead: number, things: Things): number {
  if (!first) return 1;
  // A kit and one of its parts are two items, and a SKU and an ASIN are one.
  if (others[0]?.thing === first.thing) {
    return 2 + below(2, stir(seedOf("how many parts"), lead));
  }
  const second = others.find(({ thing }) => !areOneProduct(first.thing, thing, things));
  if (!second) return 1;
  const count = things.count(second.thing);
  if (count <= 6) return count;
  // The more a row is about, the more of them there are.
  return Math.max(others.length - 1, 1) + below(3, stir(seedOf("how many beside"), lead));
}

/** One combination: a leading thing and its companions. */
function together([first, ...others]: Link[], lead: number, turn: number, things: Things) {
  const chosen = new Map([[(first as Link).thing, lead]]);
  const row: Combination = [lead];
  for (const link of others) {
    const number = companion(link, turn, chosen, things);
    if (!chosen.has(link.thing)) chosen.set(link.thing, number);
    row.push(number);
  }
  return row;
}

/** The combinations of things that come together, at most `most`; the many lead the few. */
export function combinations(about: Link[], most: number, things: Things): Combination[] {
  const [first, ...others] = about;
  if (!first) return [[]];
  const all = others.length && things.kind(first.thing) !== "record" ? MOST_LEADS : most;
  const ofParts = others.some(({ thing }) => thing === first.thing);
  const count = ofParts ? wholesOf(first.thing, things) : things.count(first.thing);
  const leads = Math.min(count, all);
  const found = new Map<string, Combination>();
  for (let lead = 1; lead <= leads && found.size < most; lead++) {
    for (let turn = 0; turn < turnsFor(about, lead, things); turn++) {
      const row = together(about, lead, turn, things);
      found.set(row.join(), row);
    }
  }
  return [...found.values()];
}

// ---- the rows

/** The thing each row points at under `link`, which follows from what the row is about. */
function pointedAt(
  link: Link,
  keys: RowKeys,
  shape: RowShape,
  roles: Map<string, Link>,
  things: Things
): Int32Array {
  for (const [role, { thing }] of roles) {
    if (thing === link.thing) continue;
    const parents = things.parentsOf(thing, link.thing);
    if (parents) return (keys.things.get(role) as Int32Array).map((number) => parents[number] ?? 1);
  }
  const alike = counterpart(link, shape, roles.values(), things);
  if (alike) return keys.things.get(alike.role) as Int32Array;
  const base = seedOf(`points at|${link.role}`);
  const about = shape.about.map(({ role }) => role).sort();
  const parts = about.map((role) => keys.things.get(role) as Int32Array);
  const count = things.count(link.thing);
  return Int32Array.from({ length: keys.count }, (_, row) => {
    let seed = base;
    for (const part of parts) seed = stir(seed, part[row] as number);
    return 1 + below(count, seed);
  });
}

/** Adds the things a row points at beside those it is about, the many before the few. */
function addLinks(keys: RowKeys, shape: RowShape, things: Things): RowKeys {
  const roles = new Map(shape.about.map((link) => [link.role, link]));
  const others = [...shape.links.values()]
    .filter(({ role }) => !keys.things.has(role))
    .sort((a, b) => things.count(b.thing) - things.count(a.thing) || (a.role < b.role ? -1 : 1));
  for (const link of others) {
    if (keys.things.has(link.role)) continue;
    keys.things.set(link.role, pointedAt(link, keys, shape, roles, things));
    roles.set(link.role, link);
  }
  return keys;
}

/** The days a table has rows for. An order has one day; what is no record has a row on every day. */
function daysOf({ day }: RowShape, calendar: Calendar, latest?: number): number[] | undefined {
  return day && daysWithData(calendar, day.every).slice(0, latest);
}

/** Once round the things: which kind of row, on which day. */
type Round = [kind: number, day: number | undefined];

/** The things come once for each day, and again for each kind of row, which has only its own days. */
function roundsOf({ kinds }: RowShape, days: Array<number | undefined>): Round[] {
  return (kinds?.every ?? ["day" as const]).flatMap((every, kind) =>
    days
      .filter((day) => day === undefined || every === "day" || startOf(day, every) === day)
      .map((day): Round => [kind, day])
  );
}

/**
 * The rows of a table that is about `about`, on each of its days: all of them,
 * or only the `latest`.
 */
export function rowKeys(
  shape: RowShape,
  about: Combination[],
  things: Things,
  calendar: Calendar,
  latest?: number
): RowKeys {
  const made = recordDays(shape.about, about, things, calendar);
  const days = made ? undefined : daysOf(shape, calendar, latest);
  const rounds = roundsOf(shape, days ?? [undefined]);
  const count = about.length * rounds.length;
  const each = (of: (row: number) => number): Int32Array =>
    Int32Array.from({ length: count }, (_, row) => of(row));
  const roundOf = (row: number): Round => rounds[Math.floor(row / about.length)] as Round;
  const keys: RowKeys = { count, about, things: new Map(), made };
  shape.about.forEach(({ role }, part) => {
    keys.things.set(
      role,
      each((row) => about[row % about.length]?.[part] as number)
    );
  });
  if (days) keys.days = each((row) => roundOf(row)[1] as number);
  else if (shape.day) keys.days = made;
  if (shape.kinds) keys.kind = each((row) => roundOf(row)[0]);
  if (shape.rowThing)
    keys.things.set(
      shape.rowThing.role,
      each((row) => row + 1)
    );
  return addLinks(keys, shape, things);
}
