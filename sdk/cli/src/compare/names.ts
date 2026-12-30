/**
 * What each text of a screen is called: the words a person reads with it, and
 * which of several things that are made alike it is in, as a row or a card.
 *
 * A page does not say what its cards are. But boxes made alike that have their
 * own words at the same place are a list of things, and those words are their
 * names. The rows of its tables are one such list.
 */

import { hasWords, readingOf, saysSomething } from "./reading.js";
import { cut } from "./say.js";
import type { Both } from "./shapes.js";
import { isSeen, type Spot } from "./spot.js";

export interface Text extends Spot {
  /** The heading of its column, else the words beside it; empty when there are none that name it. */
  what: string;
  /** The row it is in, else the nearest card; empty when it is in none. */
  where: string;
  /** All the names of what it is in, the nearest first. */
  within: string[];
}

/** All that is written on a chart is one text here, at the chart itself. */
export const isChart = ({ at }: Spot): boolean => /svg\d+$/.test(at);
export const A_CHART = "a chart";

export function push<K, V>(into: Map<K, V[]>, key: K, value: V): void {
  const list = into.get(key);
  if (list) list.push(value);
  else into.set(key, [value]);
}

/** How many times each of them is there. */
export function counted(texts: Iterable<string>): Map<string, number> {
  const counts = new Map<string, number>();
  for (const text of texts) counts.set(text, (counts.get(text) ?? 0) + 1);
  return counts;
}

/** `td2>div0`, inside its row or on the page. */
export const placeOf = ({ at }: Spot): string => at.split(" :: ").at(-1) ?? "";

/** An element of the page: the way to it, and that of all that are made like it. */
interface Box {
  at: string;
  kind: string;
}

/** The elements around a text, from the smallest out. All rows of a page are of one kind. */
function boxesAround(spot: Spot): Box[] {
  const steps = placeOf(spot).split(">");
  const kinds = steps.map((step) => step.replace(/\d+$/, ""));
  if (spot.row !== null) {
    steps.unshift(`row ${spot.row}`);
    kinds.unshift("row");
  }
  return steps.map((_, out) => {
    const upTo = steps.length - out;
    return { at: steps.slice(0, upTo).join(">"), kind: kinds.slice(0, upTo).join(">") };
  });
}

/** A place in the things of a list has their names when so many of them say something there that no other does. */
export const NAMED = 0.5;

/** The texts in each element, by the way to it. */
type Texts = Map<string, Spot[]>;

/**
 * The places that have the names of the things in a list, each with how many it
 * told apart on all looks at a screen. In a view of two rows their states do so
 * as well as their items; the whole list has shown which of the two is the name.
 */
export type Telling = Map<string, number>;

/** Each version has its own: a column of names that is called something else now is another place. */
export const noneYet = (): Both<Telling> => [new Map(), new Map()];

/** Words with a number of their own, as `103,968 units`, are something said of a thing and not its name. */
const isTitle = ({ text }: Spot): boolean => hasWords(text) && readingOf(text).values.length === 0;

/** Where a box has several titles at places made alike, each is that of one thing in it, and not its own. */
function ofItself(titles: Spot[]): Spot[] {
  const madeOf = (spot: Spot) => `${spot.col} ${placeOf(spot).replace(/\d+(?=>)/g, "")}`;
  const times = counted(titles.map(madeOf));
  return titles.filter((spot) => times.get(madeOf(spot)) === 1);
}

/**
 * Name boxes that are made alike, each by its own words, at the place that tells
 * the most of them apart. A mark that one of them has today, as `Late`, names nothing.
 */
function nameAlike(kind: string, boxes: Texts, names: Map<string, string>, telling: Telling): void {
  const own = new Map([...boxes].map(([box, spots]) => [box, spots.filter(isTitle)]));
  const said = counted([...own.values()].flatMap((all) => [...new Set(all.map((x) => x.text))]));
  const placeIn = (box: string, spot: Spot): string =>
    `${kind}\0${spot.col || boxesAround(spot)[0]?.at.slice(box.length)}`;
  const apart = new Map<string, number>();
  for (const [box, spots] of own) {
    const titles = ofItself(spots.filter(({ text }) => said.get(text) === 1));
    own.set(box, titles);
    for (const place of new Set(titles.map((spot) => placeIn(box, spot)))) {
      apart.set(place, (apart.get(place) ?? 0) + 1);
    }
  }
  // One box alone is a part of the page, and no list.
  const enough = Math.max(2, own.size * NAMED);
  for (const [place, times] of apart) {
    if (times >= enough) telling.set(place, (telling.get(place) ?? 0) + times);
  }
  const tells = (box: string, title: Spot): number => telling.get(placeIn(box, title)) ?? 0;
  for (const [box, titles] of own) {
    const [name] = titles
      .filter((title) => tells(box, title) > 0)
      .sort((a, b) => tells(box, b) - tells(box, a));
    if (name) names.set(box, name.text);
  }
}

/** How far two texts are from each other on the screen. */
function gap(a: Spot, b: Spot): number {
  const across = Math.max(a.x - b.x - b.width, b.x - a.x - a.width, 0);
  const down = Math.max(a.y - b.y - b.height, b.y - a.y - a.height, 0);
  return across + down;
}

/** Says what a number is held against, and not what it is. */
const AGAINST = /^(?:vs|versus|than|compared)\b/i;
/** The button, or the bar of links, that a text is on. */
const controlOf = ({ at }: Spot): string => /^.*(?:button|nav)\d+(?=>|$)/.exec(at)?.[0] ?? "";

/** The nearest words to a number are not its name when they say how many of something else there are. */
const NEXT_TO = "next to ";
const LONGEST_WORDS = 28;

/** The words nearest to a number, in the smallest box that has any. Those of a button beside it are not its name. */
function besideOf(spot: Spot, texts: Texts): string {
  for (const { at } of boxesAround(spot)) {
    const [first, ...others] = (texts.get(at) ?? []).filter(
      (one) =>
        one !== spot &&
        hasWords(one.text) &&
        !AGAINST.test(one.text) &&
        spot.at.startsWith(controlOf(one))
    );
    if (!first) continue;
    const nearest = others.reduce((a, b) => (gap(a, spot) <= gap(b, spot) ? a : b), first);
    const words = cut(readingOf(nearest.text).words, LONGEST_WORDS);
    return isTitle(nearest) ? nearest.text : `${NEXT_TO}“${words}”`;
  }
  return "";
}

/** Up to so many numbers made alike are tiles, each with a name of its own; more are a list. */
const FEW = 8;
/** In a list, words beside a good share of the numbers say what each of them is; beside one alone, how it is today. */
const SHARE = 0.2;

/** The words beside each number that has neither a heading nor words of its own, when they name it. */
function labels(spots: Spot[], texts: Texts): Map<Spot, string> {
  const alike = new Map<string, Spot[]>();
  const beside = new Map<Spot, string>();
  for (const spot of spots) {
    if (spot.col !== "" || hasWords(spot.text)) continue;
    beside.set(spot, besideOf(spot, texts));
    push(alike, `${boxesAround(spot)[0]?.kind} ${readingOf(spot.text).shape}`, spot);
  }
  for (const all of alike.values()) {
    const times = counted(all.map((spot) => beside.get(spot) ?? ""));
    for (const spot of all) {
      const isSign = (times.get(beside.get(spot) ?? "") ?? 0) / all.length < SHARE;
      if (all.length > FEW && isSign) beside.delete(spot);
    }
  }
  return beside;
}

/** All texts of a page that a person sees and reads, each with what it is called. */
export function namedTexts(page: readonly Spot[], telling: Telling = new Map()): Text[] {
  const spots = page.filter((spot) => isSeen(spot) && saysSomething(spot.text));
  const texts: Texts = new Map();
  const kinds = new Map<string, Texts>();
  for (const spot of spots) {
    for (const { at, kind } of boxesAround(spot)) {
      push(texts, at, spot);
      kinds.set(kind, (kinds.get(kind) ?? new Map()).set(at, texts.get(at) ?? []));
    }
  }
  const names = new Map<string, string>();
  for (const [kind, alike] of kinds) nameAlike(kind, alike, names, telling);
  const beside = labels(spots, texts);
  return spots.map((spot) => {
    const words = spot.col || (beside.get(spot) ?? "");
    const around = boxesAround(spot).map(({ at }) => names.get(at) ?? "");
    const within = around.filter((name) => ![words, spot.text, ""].includes(name));
    // In a card, its title says more than what is said there of another number.
    const what = within.length > 0 && words.startsWith(NEXT_TO) ? "" : words;
    // Nothing is around a row.
    const where = spot.row === null ? within[0] : around.at(-1) || spot.row;
    return { ...spot, what, where: where ?? "", within };
  });
}
