/**
 * One reading of a piece of source: which way each open choice went, and how
 * much work it took.
 *
 * Where the source branches on something it does not tell, both ways are
 * taken. Rather than copy the whole state at every branch, the reading starts
 * again from nothing and follows the choices made before, then the other one.
 */

import { isUnknown, type Unknown } from "./unknown.js";

/** The program being read threw, so this way through it leads nowhere. */
export class Thrown extends Error {
  readonly value: unknown;

  constructor(value: unknown) {
    super("the source throws here");
    this.value = value;
  }
}

/** This way is not followed to its end: it is a loop that never ends, most likely. */
export class GivenUp extends Error {}

/** For all the ways of one reading together. */
const STEPS = 300_000;
const DEPTH = 220;
const WAYS = 192;

export interface Ways<T> {
  found: T[];
  /** Some ways were left out, or could not be followed to their end. */
  cut: boolean;
}

export class Machine {
  /**
   * What a screen's own state is read as: anything at all, or what it is when
   * the screen opens. The second is tried when the first tells too little.
   */
  state: "any" | "first" = "any";
  private plan: readonly number[] = [];
  private taken: number[] = [];
  private waiting: number[][] = [];
  private readonly decided = new Map<Unknown, boolean>();
  /** Unknowns that turned out to be one certain value. */
  private readonly values = new Map<Unknown, unknown>();
  private readonly made = new Map<unknown, unknown>();
  private steps = 0;
  private depth = 0;

  /** Runs `read` once for every way its open choices can go. */
  everyWay<T>(read: () => T): Ways<T> {
    const found: T[] = [];
    let cut = false;
    this.waiting = [[]];
    this.steps = 0;
    for (let ways = 0; this.waiting.length > 0; ways += 1) {
      if (ways === WAYS || this.steps > STEPS) return { found, cut: true };
      this.startAgain(this.waiting.shift() ?? []);
      try {
        found.push(read());
      } catch (error) {
        if (error instanceof Thrown) continue;
        if (!(error instanceof GivenUp || error instanceof RangeError)) throw error;
        cut = true;
      }
    }
    return { found, cut };
  }

  private startAgain(plan: readonly number[]): void {
    this.plan = plan;
    this.taken = [];
    this.decided.clear();
    this.values.clear();
    this.made.clear();
    this.depth = 0;
  }

  /** What `make` gives, made once on this way: the names of a file, for example. */
  once<T>(key: unknown, make: () => T): T {
    if (!this.made.has(key)) this.made.set(key, make());
    return this.made.get(key) as T;
  }

  /** Which of `count` ways to go here. */
  pick(count: number): number {
    const planned = this.plan[this.taken.length];
    if (planned === undefined) {
      for (let other = 1; other < count; other += 1) this.waiting.push([...this.taken, other]);
    }
    this.taken.push(planned ?? 0);
    return planned ?? 0;
  }

  /** Whether `value` counts as true; an unknown is both, in turn, and stays what it was. */
  isTrue(value: unknown): boolean {
    if (!isUnknown(value)) return Boolean(value);
    const { denies, asks } = value.hints;
    if (denies) return !this.isTrue(denies);
    // What is one thing already is no other.
    if (asks && this.values.has(asks.whole)) return this.values.get(asks.whole) === asks.is;
    const known = this.decided.get(value);
    if (known !== undefined) return known;
    const truth = this.pick(2) === 0;
    this.decided.set(value, truth);
    if (truth && asks) this.values.set(asks.whole, asks.is);
    return truth;
  }

  /** Whether `value` is missing (`null` or `undefined`); decided like `isTrue`. */
  isMissing(value: unknown): boolean {
    return isUnknown(value) ? !this.isTrue(value) : value === null || value === undefined;
  }

  step(): void {
    this.steps += 1;
    if (this.steps > STEPS) throw new GivenUp();
  }

  /** Runs `read` one call deeper. */
  deeper<T>(read: () => T): T {
    if (this.depth > DEPTH) throw new GivenUp();
    this.depth += 1;
    const found = read();
    this.depth -= 1;
    return found;
  }
}
