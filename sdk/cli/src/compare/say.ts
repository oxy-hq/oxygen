/** The words for what was found, the same on the terminal and in the report. */

import { hasWords, type Way } from "./reading.js";
import type { Change } from "./summary.js";
import type { Found } from "./walk.js";

export const count = (n: number): string => n.toLocaleString("en-US");

export const many = (n: number, one: string): string => `${count(n)} ${one}${n === 1 ? "" : "s"}`;

/** As many of `items` as `most`, and how many more there are. */
export function some(items: string[], most: number): string {
  const rest = items.length - most;
  return items.slice(0, most).join(", ") + (rest > 0 ? ` +${count(rest)}` : "");
}

export const quoted = (text: string): string => `“${text}”`;

/** At most so many letters of it. */
export const cut = (text: string, most: number): string =>
  text.length <= most ? text : `${text.slice(0, most - 1).replace(/[\s·…]+$/, "")}…`;

/** Two texts without the words they share at both ends: `7` and `6` of `7 suppliers` and `6 suppliers`. */
function whatDiffers(before: string, after: string): string[] {
  const [a, b] = [before.split(" "), after.split(" ")];
  const shortest = Math.min(a.length, b.length);
  let start = 0;
  while (start < shortest && a[start] === b[start]) start += 1;
  let end = 0;
  while (end < shortest - start && a.at(-1 - end) === b.at(-1 - end)) end += 1;
  // Where one only has more words than the other, the word beside them is said in both.
  const isPart = start + end === shortest;
  if (isPart && start > 0) start -= 1;
  else if (isPart) end -= 1;
  return [a, b].map((words) => words.slice(start, words.length - end).join(" "));
}

/** A phone may write a whole row on one line, with dots in it: only the parts that are not the same. */
function partsApart(before: string, after: string): readonly [string, string] {
  const [a, b] = [before.split(" · "), after.split(" · ")];
  const apart = (parts: string[]) => parts.filter((_, at) => a[at] !== b[at]).join(" · ");
  return [apart(a), apart(b)];
}

/** `71,760 → 62,484`: the words around a number are in the name of it. */
export function moveOf({ before, after }: Found): string {
  const [was, is] = partsApart(before, after);
  return (
    (hasWords(was) && hasWords(is) ? whatDiffers(was, is) : [was, is])
      // A dot before a number is no part of it, nor is half a pair of brackets.
      .map((text) => text.replace(/^(?:[·•|]\s*|\((?!.*\)))/, "") || "nothing")
      .join(" → ")
  );
}

/** Two texts up to this long are quoted whole. */
const LONG = 48;

const inShort = (before: string, after: string): string[] =>
  Math.max(before.length, after.length) <= LONG
    ? [before, after]
    : whatDiffers(before, after).map((text) => cut(text, LONG));

/** How many went which way, the most first: `20 of 47 lower, 3 now empty`. */
export function waysLine({ found, compared }: Change): string {
  const ways = new Map<Way, number>();
  for (const { way } of found) if (way) ways.set(way, (ways.get(way) ?? 0) + 1);
  return [...ways]
    .sort((a, b) => b[1] - a[1])
    .map(
      ([way, n], at) =>
        `${count(n)}${at === 0 && compared > 0 ? ` of ${count(compared)}` : ""} ${way}`
    )
    .join(", ");
}

/** Which screens of the new version its own code stops at. */
export const brokenLine = (screens: string[]): string =>
  `${many(screens.length, "screen")} of the new version ${screens.length === 1 ? "does" : "do"} not open well: ${some(screens, NAMED)}`;

/** What numbers are called that stand under no heading, and are not in both versions. */
export const NUMBERS = "numbers";

const distinct = (texts: string[]): string[] => [...new Set(texts)];
/** So many are named on one line. */
const NAMED = 5;

/** What became of something, and what is said when it may be in a view that nobody opened. */
const BECAME = {
  new: ["new", "new on the first view"],
  old: ["gone", "not on the first view any more"]
} as const;

/**
 * What is now what, the most first: `“Late” is now “Covered” in 5 rows of Status,
 * “Covered” is now “Late” in 2`. Of many that are each once the first is told.
 */
function becameLine({ kind, name, inRows, found }: Change): string {
  const ways = new Map<string, Found[]>();
  for (const one of found) {
    const way = `${one.before}\0${one.after}`;
    ways.set(way, [...(ways.get(way) ?? []), one]);
  }
  const all = [...ways.values()].sort((a, b) => b.length - a.length);
  const told = all.filter((way, at) => at === 0 || way.length > 1 || all.length === 2).slice(0, 3);
  const lines = told.map(([one, ...more], at) => {
    const [was, is] = inShort(one?.before ?? "", one?.after ?? "").map(quoted);
    const rows = at === 0 ? `${many(more.length + 1, "row")} of ${name}` : count(more.length + 1);
    const place = inRows ? ` in ${rows}` : at === 0 && name !== "" ? ` ${name}` : "";
    return `${was} is now ${is}${place}`;
  });
  const rest = found.length - told.flat().length;
  const others = rest > 0 ? [`+${many(rest, "other")}`] : [];
  return (kind === "column" ? "column " : "") + [...lines, ...others].join(", ");
}

/** What became of rows, of a column, or of words. */
export function changeLine(change: Change): string {
  const { kind, has, name, inRows, found, isBehind } = change;
  if (has === "both") return becameLine(change);
  const named = distinct(found.map(({ before, after }) => cut(after || before, LONG)));
  const what = kind === "column" ? "column " : name === NUMBERS ? `${NUMBERS} ` : "";
  const where = inRows ? ` in ${many(found.length, "row")} of ${name}` : ` ${name}`;
  const place = name === "" || name === NUMBERS ? "" : where;
  if (kind === "row") {
    const rows = `${many(found.length, "row")} ${has === "new" ? "more" : "fewer"}`;
    return `${rows}${isBehind ? " on the first view" : ""}${place}: ${some(named, NAMED)}`;
  }
  return `${BECAME[has][Number(isBehind)]}${place}: ${what}${some(named.map(quoted), NAMED)}`;
}
