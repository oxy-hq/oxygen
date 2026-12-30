/** What a number is made of: pieces of SQL, each with the pieces that it rests on itself. */

import { createHash } from "node:crypto";
import type { SqlToken } from "./tokens.js";

/** A text with SQL in it, and the lines of its file. */
export interface SqlText {
  path: string;
  written: string;
  lineAt(place: number): number;
}

/** A piece of SQL that numbers rest on. */
export interface Piece {
  /** What it says something about: a column, `WHERE`, `JOIN`. */
  about: string;
  /** Where it stands: the names of the queries around it, and its own. */
  slot: string;
  tokens: readonly SqlToken[];
  /** What it says, see `followed`; empty when that is all said behind it. */
  words: string;
  text: SqlText;
  /**
   * For a `LEFT JOIN` that nothing is taken from, what decides its rows: it
   * moves a number only when it finds two of them for one.
   */
  unused?: Made;
  /** The names in it that none of the tables around it has, when all of their columns are known. */
  missing?(): string[];
}

const MARK = "\ue000";

/**
 * In the words of a piece, the name of a column that a query of its own makes.
 * It is shown and says nothing: what it stands for is said behind the piece.
 */
export const followed = (name: string): string => `${MARK}${name}${MARK}`;

const NAMES = new RegExp(followed(`[^${MARK}]*`), "g");

/** A piece of what is written at `slot`. */
export const pieceAt = (
  { slot, text }: { slot: string; text: SqlText },
  about: string,
  tokens: readonly SqlToken[],
  words: string,
  own = about
): Piece => ({
  about,
  slot: `${slot} ${own}`,
  tokens,
  // One that is but such a name hands it on.
  words: words.replace(NAMES, "") && words,
  text
});

/** A piece, and what that is made of. Both are worked out when somebody asks. */
export class Made {
  private found?: Made[];
  private own?: Piece;
  private behind?: readonly Made[];
  private told?: readonly Made[];
  private known?: string;

  constructor(
    private readonly look: () => Made[],
    private readonly say?: () => Piece | undefined
  ) {}

  get piece(): Piece | undefined {
    this.own ??= this.say?.();
    return this.own;
  }

  get from(): readonly Made[] {
    if (!this.found) {
      // What is made of itself is not asked again.
      this.found = [];
      this.found = this.look();
    }
    return this.found;
  }

  /** What tells something of all it rests on, as often as it is named. */
  private get rests(): readonly Made[] {
    this.behind ??= this.from.flatMap(({ telling }) => telling);
    return this.behind;
  }

  /**
   * Itself. But one that says nothing, and rests on one thing and on what that
   * one rests on anyway, is that one: a query in between only hands it on.
   */
  get telling(): readonly Made[] {
    if (!this.told) {
      this.told = [];
      const { words = "", unused } = this.piece ?? {};
      if (!unused) this.told = words === "" ? this.handedOn() : [this];
    }
    return this.told;
  }

  private handedOn(): readonly Made[] {
    const [first, ...more] = new Set(this.rests);
    return !first || more.every((each) => first.rests.includes(each))
      ? this.rests.slice(0, 1)
      : [this];
  }

  /** The same for two that say the same of the same. */
  get id(): string {
    if (this.known === undefined) {
      // What is made of itself is not asked again.
      this.known = "";
      const words = this.piece?.words.replace(NAMES, MARK) ?? "";
      const all = [words, ...this.rests.map(({ id }) => id)];
      this.known = createHash("sha1").update(all.join("\n")).digest("base64");
    }
    return this.known;
  }
}

/** The same for two that are made of the same. */
export const idOf = (made: readonly Made[]): string => new Made(() => [...made]).id;

/** The same without some queries, given by their slot. */
export function leaveOut(queries: readonly string[], made: readonly Made[]): readonly Made[] {
  if (queries.length === 0) return made;
  const isIn = ({ piece }: Made): boolean =>
    queries.some((query) => piece?.slot.startsWith(`${query} `));
  const copies = new Map<Made, Made>();
  const copyOf = (each: Made): Made => {
    const copy =
      copies.get(each) ??
      new Made(
        () => left(each.from),
        () => each.piece
      );
    copies.set(each, copy);
    return copy;
  };
  // A window looks at the rows of all, and so can a query inside of a formula.
  const looksAround = ({ piece }: Made): boolean => / over |\(query\)/.test(piece?.words ?? "");
  const left = (all: readonly Made[]): Made[] =>
    all.filter((each) => !isIn(each)).map((each) => (looksAround(each) ? each : copyOf(each)));
  return left(made);
}

/** Everything that `made` rests on, the nearest first; what does not count is not followed. */
export function under(made: Iterable<Made>, counts: (each: Made) => boolean = () => true) {
  const all = new Set([...made].filter(counts));
  // A set takes new items while it is gone through.
  for (const { from } of all) for (const each of from) if (counts(each)) all.add(each);
  return all;
}
