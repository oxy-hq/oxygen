/**
 * A value the source does not tell: what a person picks, what a server
 * answers, the clock. Working out a question goes on with it, and whatever is
 * made from it is unknown as well.
 */

import type { FunctionNode } from "../source.js";

/** Stands in a text for the part that is not known. */
export const HOLE = "\u0000";

/** What is known about an unknown all the same. */
interface Hints {
  /** What it says as a text, with a hole where the rest goes. */
  text?: string;
  /** It is the JSON text of this value. */
  json?: { value: unknown };
  /** It says whether `whole` is `is`: yes or no, and never yes for two values at once. */
  asks?: { whole: Unknown; is: unknown };
  /** It is true when that one is not. */
  denies?: Unknown;
}

const NOBODY: ReadonlySet<FunctionNode> = new Set();

export class Unknown {
  /** The functions it was a parameter of: whoever calls them may know it. */
  readonly from: ReadonlySet<FunctionNode>;
  readonly hints: Hints;
  private readonly parts = new Map<unknown, Unknown>();
  private readonly answers = new Map<unknown, Unknown>();
  private denial?: Unknown;

  constructor(from: ReadonlySet<FunctionNode> = NOBODY, hints: Hints = {}) {
    this.from = from;
    this.hints = hints;
  }

  /** A part of it. The same part is the same unknown, so a choice made on it holds. */
  part(key: unknown): Unknown {
    const known = this.parts.get(key) ?? new Unknown(this.from);
    this.parts.set(key, known);
    return known;
  }

  /** Whether it is `value`. The same question is the same unknown, wherever it is asked. */
  is(value: unknown): Unknown {
    const known =
      this.answers.get(value) ?? new Unknown(this.from, { asks: { whole: this, is: value } });
    this.answers.set(value, known);
    return known;
  }

  /** What is true when this is not. */
  not(): Unknown {
    this.denial ??= this.hints.denies ?? new Unknown(this.from, { denies: this });
    return this.denial;
  }

  /** JavaScript itself needs the value, for example to put texts together. */
  [Symbol.toPrimitive](): never {
    throw new Unreadable(this);
  }
}

/** A built-in function was handed an unknown and needed to look inside. */
export class Unreadable extends Error {
  readonly value: Unknown;

  constructor(value: Unknown) {
    super("a value that the source does not tell");
    this.value = value;
  }
}

export const isUnknown = (value: unknown): value is Unknown => value instanceof Unknown;

/** An unknown made from `values`: it depends on everything they depend on. */
export function unknownOf(values: readonly unknown[], hints?: Hints): Unknown {
  return new Unknown(new Set(values.filter(isUnknown).flatMap(({ from }) => [...from])), hints);
}

/** On an object that may hold more than is known of it: whatever else that is. */
const REST = Symbol("the rest");

/** From now on `thing` may hold more than is known of it. A copy of it may, too. */
export function open(thing: object, rest: Unknown): void {
  (thing as { [REST]?: Unknown })[REST] ??= rest;
}

/** What else `thing` may hold; `undefined` when all of it is known. */
export const restOf = (thing: object): Unknown | undefined => (thing as { [REST]?: Unknown })[REST];

/** Everything unknown in `value`, however deep. */
export function unknownsIn(value: unknown): Unknown[] {
  if (isUnknown(value)) return [value];
  if (typeof value !== "object" || value === null) return [];
  const rest = restOf(value);
  const inside = value instanceof Map || value instanceof Set ? [...value] : Object.values(value);
  return [...(rest ? [rest] : []), ...inside.flatMap(unknownsIn)];
}
