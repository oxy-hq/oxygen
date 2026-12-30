/** Where two versions of a number part, in as few words as it takes. */

import { idOf, type Made, type Piece, under } from "./made.js";
import type { SqlToken } from "./tokens.js";

/** A piece as it is and as it was; one of the two is absent for what came or went. */
export interface Difference {
  now?: Piece;
  was?: Piece;
}

/** All that something is made of, the nearest first. */
export const piecesOf = (made: Iterable<Made>): Piece[] =>
  [...under(made)].flatMap(({ piece }) => piece ?? []);

/**
 * What fields are that only hand a column on, and what decides the rows of the
 * queries on the way to it: the first pieces that say something.
 */
export function handedOn(fields: readonly Made[]): Piece[] {
  // Its formula, and what else a field says itself, `type: string` for example.
  const own = fields.flatMap(({ from }) => from);
  const hands = ({ piece }: Made): boolean => !piece?.words && piece?.about !== "FROM";
  const first = [...under(own, hands)].flatMap(({ from }) => from);
  return first.flatMap(({ piece }) => (piece?.words ? piece : []));
}

const inWords = ({ about, words }: Piece): string => words && `${about} ${words}`;
const inPlace = ({ slot, tokens }: Piece): string =>
  [slot, ...tokens.map(({ text }) => text)].join(" ");

const bySlot = (pieces: readonly Piece[]): Map<string, Piece> =>
  new Map(pieces.map((piece) => [piece.slot, piece]));

/** What only one of the two has, together with what stands at its place in the other. */
export function differencesOf(
  now: readonly Piece[],
  live: readonly Piece[],
  nameOf = inWords
): Difference[] {
  const only = (own: readonly Piece[], other: readonly Piece[]): Piece[] => {
    const known = new Set(["", ...other.map(nameOf)]);
    return own.filter((piece) => {
      if (piece.unused || known.has(nameOf(piece))) return false;
      return known.add(nameOf(piece));
    });
  };
  const saysNothing = (piece: Piece): boolean => nameOf(piece) === "";
  const [came, went] = [only(now, live), only(live, now)];
  const [nowAt, wasAt] = [bySlot(now.filter(saysNothing)), bySlot(live.filter(saysNothing))];
  const wentFrom = bySlot(went);
  const isAnew = new Set(came.map(({ slot }) => slot));
  return [
    ...came.map((piece) => ({
      now: piece,
      was: wentFrom.get(piece.slot) ?? wasAt.get(piece.slot)
    })),
    ...went.flatMap((was) => (isAnew.has(was.slot) ? [] : { was, now: nowAt.get(was.slot) }))
  ];
}

/**
 * What is not the same in two versions of a number, as far as it `isNews`.
 * Where they say the same, it is what stands where: a filter of two queries
 * that was taken out of one. One that nobody can show is empty.
 */
export function partingOf(
  now: readonly Made[],
  live: readonly Made[],
  isNews: (difference: Difference) => boolean = () => true,
  /** Queries were left out in front of others, which stand at another place now. */
  isMoved = false
): Difference[] {
  if (idOf(now) === idOf(live)) return [];
  const [after, before] = [piecesOf(now), piecesOf(live)];
  const shown = (isMoved ? [inWords] : [inWords, inPlace]).map((nameOf) =>
    differencesOf(after, before, nameOf).filter(isNews)
  );
  return shown.find((each) => each.length > 0) ?? [{}];
}

const BEHIND = new WeakMap<Made, Made[]>();

const unusedOf = (pieces: readonly Piece[]): Made[] => pieces.flatMap(({ unused }) => unused ?? []);

/** The joins that nothing is taken from, by what decides the rows they find; also those behind one of them. */
function unusedIn(pieces: readonly Piece[]): Map<string, Made> {
  const joins = new Set(unusedOf(pieces));
  for (const join of joins) {
    const behind = BEHIND.get(join) ?? unusedOf(piecesOf([join]));
    BEHIND.set(join, behind);
    for (const each of behind) joins.add(each);
  }
  return new Map([...joins].map((join) => [idOf([join]), join]));
}

/** The joins that nothing is taken from, and that find other rows than those of `other`. */
export function unusedJoins(own: readonly Piece[], other: readonly Piece[]): Piece[] {
  const known = unusedIn(other);
  return [...unusedIn(own)].flatMap(([rows, { piece }]) =>
    piece && !known.has(rows) ? piece : []
  );
}

export interface Said {
  /** The part of the query it is in: `WHERE`, or a column's name. */
  where: string;
  /** What is written there now, or came to it. Absent when something only went. */
  now?: string;
  /** What was written there before, or went from it. Absent when something only came. */
  was?: string;
  path: string;
  line: number;
}

const LONGEST = 72;

/** As it is written, from one of its words on, without comments and on one line. */
function written({ tokens, text }: Piece, from: number): string {
  const [first, last] = [tokens[from], tokens.at(-1)];
  if (!first || !last) return "";
  return text.written
    .slice(first.start, last.end)
    .replace(/--[^\n]*|\/\*[\s\S]*?\*\//g, " ")
    .replace(/\s+/g, " ");
}

/** How many words stand in front of the first one that differs, to know the place by. */
const IN_FRONT = 3;

function partedAt(now: readonly SqlToken[], was: readonly SqlToken[]): number {
  let at = 0;
  while (at < now.length && now[at]?.text === was[at]?.text) at++;
  return at;
}

/** Nothing for the same words, when only the source they take from is another: that is said there. */
export function inShort({ now, was }: Difference): Said | undefined {
  const piece = now ?? was;
  if (!piece) return undefined;
  const parting = now && was ? partedAt(now.tokens, was.tokens) : 0;
  const isShort = [now, was].every((each) => !each || written(each, 0).length <= LONGEST);
  const from = isShort ? 0 : Math.max(parting - IN_FRONT, 0);
  // `LEFT JOIN b` became `JOIN b`.
  const isOther = now && was && now.about !== was.about;
  const inBrief = (each: Piece): string => {
    // Some say it all with their name, as `DISTINCT` does.
    const name = isOther || each.tokens.length === 0 ? [each.about] : [];
    const words = [...name, ...(from > 0 ? ["…"] : []), written(each, from)].join(" ").trim();
    return words.length > LONGEST ? `${words.slice(0, LONGEST - 1).trimEnd()}…` : words;
  };
  const said = { ...(now && { now: inBrief(now) }), ...(was && { was: inBrief(was) }) };
  if (said.now === said.was) return undefined;
  const token = piece.tokens[Math.min(parting, piece.tokens.length - 1)];
  const { path, lineAt } = piece.text;
  return { where: piece.about, ...said, path, line: lineAt(token?.start ?? 0) };
}
