/**
 * What there is to say about each screen, in the order a person wants it: the
 * numbers that moved, by what they are called, then rows and columns that came
 * or went, then words. The terminal, the report and `--json` all say this.
 */

import { A_CHART } from "./names.js";
import { asOne, hasWords, readingOf } from "./reading.js";
import { cut, NUMBERS } from "./say.js";
import type { Both } from "./shapes.js";
import { type Found, PHONE_VIEW, type ScreenWalk } from "./walk.js";

/** One thing to say, and every place where it is seen. */
export interface Change {
  kind: Found["kind"];
  /** Whether both versions have it, or which one does. */
  has: "both" | "old" | "new";
  /** What the numbers are called, or where the words are: a column, `on a chart`, or nothing to name. */
  name: string;
  /** Whether the name is the heading of a column, and each place a row of it. */
  inRows: boolean;
  /** How many numbers have this name in both versions; 0 when nobody counted. */
  compared: number;
  /** Whether the version without it has views that nobody opened: it may be in one of them. */
  isBehind: boolean;
  /** Of numbers the largest move first; of words, those that are said most often. */
  found: Found[];
}

export interface ScreenSummary {
  /** Its address, from the app's root. */
  path: string;
  label: string;
  /** The views it was looked at in, besides the one it opens with. */
  views: string[];
  /** `alone` are those of the new version that have nothing in the old one to be compared with. */
  numbers: { compared: number; same: number; alone: number };
  changes: Change[];
  /** How much more differs that is said elsewhere: with an earlier screen, or in a note on what is at another place. */
  around: number;
  /** What was wrong with the page itself, so that not all of it may be compared. */
  trouble: string[];
}

/** A line of six numbers is known by how it starts. */
const LONGEST_WORDS = 40;

/** What a number is called among the others of its screen: `Order qty`, `Order qty, “from …”`. */
function nameOf({ what, where, after, before, inRow, view }: Found): string {
  if (view === PHONE_VIEW) return "on a phone also";
  // A code among the words is another one in each row.
  const words = readingOf(after || before)
    .words.replace(/[\w#/-]*\d[\w#/-]*/g, "…")
    .replace(/^[·•|]\s*/, "");
  if (hasWords(words)) return [what, `“${cut(words, LONGEST_WORDS)}”`].filter(Boolean).join(", ");
  if (what !== "" || where === "") return what || "without a name";
  // Only its row or the title of its card says something about it.
  return inRow ? "in each row" : "on each card";
}

const headingOf = ({ spots: [old, now] }: Pick<Found, "spots">): string => (now ?? old)?.col ?? "";

/** Where words are that differ: under the heading of a column, on a chart, or in no such thing. A number alone is no word. */
function placeOf({ kind, what, before, after, spots, view }: Found): string {
  if (view === PHONE_VIEW) return "on a phone";
  if (kind !== "words") return "";
  if (what === A_CHART) return "on a chart";
  const text = after || before;
  const isNumber = !hasWords(text) && readingOf(text).values.every(({ date }) => !date);
  return headingOf({ spots }) || (isNumber ? NUMBERS : "");
}

/** What belongs together on one line. */
function lineOf(one: Found): Pick<Change, "kind" | "has" | "name" | "inRows"> {
  const { kind, before, after, view } = one;
  const isAtDesk = view !== PHONE_VIEW;
  if (kind === "number")
    return { kind, has: "both", name: nameOf(one), inRows: one.inRow && isAtDesk };
  const has = before === "" ? "new" : after === "" ? "old" : "both";
  return { kind, has, name: placeOf(one), inRows: isAtDesk && headingOf(one) !== "" };
}

const KINDS = ["number", "row", "column", "words"];
/** The columns of a list say more than the sums above it, which follow from them. */
const turnOf = ({ kind, inRows }: Change): number => KINDS.indexOf(kind) * 2 + Number(!inRows);

function changesOf({ found, unseen, behind }: ScreenWalk): Change[] {
  const lines = new Map<string, Change>();
  const hasUnopened = { old: unseen + behind[1] > 0, new: unseen + behind[0] > 0, both: false };
  for (const one of found) {
    const line = lineOf(one);
    // Words that became others outside a list are a line of their own.
    const isAlone = line.kind !== "number" && line.has === "both" && line.name === "";
    const words = isAlone ? [one.before, one.after] : [];
    const key = [line.kind, line.has, asOne(line.name), ...words].join("\0");
    // On a phone nothing is pressed.
    const isBehind = hasUnopened[line.has] || (line.has !== "both" && one.view === PHONE_VIEW);
    const known = lines.get(key) ?? { ...line, compared: 0, isBehind, found: [] };
    if (one.kind === "number" && one.view !== PHONE_VIEW) known.compared += 1;
    // All that moved on a phone is one line: there each says itself what it is.
    const named = one.view === PHONE_VIEW ? { ...one, where: one.where || one.what } : one;
    if (one.way !== "same") known.found.push(named);
    lines.set(key, known);
  }
  return [...lines.values()]
    .filter((line) => line.found.length > 0)
    .map((line) => ({ ...line, found: mostFirst(line.found) }))
    .sort((a, b) => turnOf(a) - turnOf(b));
}

/** The largest move first, and what is said in many places before what is said in one. */
function mostFirst(found: Found[]): Found[] {
  const times = new Map<string, number>();
  const saying = ({ kind, before, after }: Found) => `${kind === "words" ? before : ""}\0${after}`;
  for (const one of found) times.set(saying(one), (times.get(saying(one)) ?? 0) + 1);
  const often = (one: Found) => (one.kind === "words" ? (times.get(saying(one)) ?? 0) : 0);
  return [...found].sort((a, b) => b.by - a.by || often(b) - often(a));
}

const WHO: Both<string> = ["the old version", "the new version"];

/** `no item 12` and `no item 15` are one thing. */
const isIn = (all: string[] = [], stop: string): boolean =>
  all.some((other) => readingOf(other).shape === readingOf(stop).shape);

/** What only the code of one version stops at. */
export const newStops = ({ stops }: Pick<ScreenWalk, "stops">, at: 0 | 1 = 1): string[] =>
  stops[at].filter((stop) => !isIn(stops[1 - at], stop));

/** What the code of a page stopped at, and whether it came to rest. */
function troubleOf({ stops, restless }: ScreenWalk): string[] {
  const only = ([1, 0] as const).flatMap((at) =>
    newStops({ stops }, at).map((stop) => `only ${WHO[at]} stops with: ${stop}`)
  );
  const inBoth = stops[1].filter((stop) => isIn(stops[0], stop));
  const changing = WHO.filter((_, at) => restless[at]);
  return [
    ...only,
    ...inBoth.map((stop) => `both versions stop with: ${stop}. What is missing is not compared`),
    ...changing.map((who) => `${who} was still changing after a minute: not all may be compared`)
  ];
}

export function summaryOf(screen: ScreenWalk): ScreenSummary {
  const { path, label, found, seen, around, aside } = screen;
  const numbers = found.filter(({ kind, view }) => kind === "number" && view !== PHONE_VIEW);
  const isAlone = ({ kind, before, after }: Found) =>
    kind === "words" && before === "" && readingOf(after).values.length > 0;
  return {
    path,
    label,
    views: seen.filter((view) => view !== ""),
    numbers: {
      compared: numbers.length,
      same: numbers.filter(({ way }) => way === "same").length,
      alone: found.filter(isAlone).length
    },
    changes: changesOf(screen),
    around: around.length + aside,
    trouble: troubleOf(screen)
  };
}

/** Nothing to tell of on this screen, besides what stands `around` it. */
export const isSame = ({ changes, trouble }: ScreenSummary): boolean =>
  changes.length + trouble.length === 0;

/** Those screens, by what can be said of them. How something is drawn is not compared. */
export function sameScreens(screens: ScreenSummary[]): Array<[says: string, ScreenSummary[]]> {
  const same = screens.filter(isSame);
  const all: Array<[string, ScreenSummary[]]> = [
    ["The same words and numbers", same.filter(({ around }) => around === 0)],
    ["Otherwise the same words and numbers", same.filter(({ around }) => around > 0)]
  ];
  return all.filter(([, those]) => those.length > 0);
}
