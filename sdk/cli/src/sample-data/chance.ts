/**
 * Numbers that look drawn by chance and are not.
 *
 * Each follows from a seed, and a seed from what is asked about: a column, a
 * thing, a day. So the same question has the same answer on every run and
 * every machine. Only whole numbers and the four plain operations are used:
 * `Math.exp` and `Math.pow` may differ in their last digit between machines.
 */

export type Seed = number;

/** A seed out of a text. */
export function seedOf(text: string): Seed {
  let hash = 0x811c9dc5;
  for (let at = 0; at < text.length; at++) {
    hash = Math.imul(hash ^ text.charCodeAt(at), 0x01000193);
  }
  return hash >>> 0;
}

/** The seed with one more number in it, such as which item or which day. */
export function stir(seed: Seed, number: number): Seed {
  let hash = Math.imul(seed ^ Math.imul(number + 0x9e37, 0x9e3779b1), 0x85ebca6b);
  hash ^= hash >>> 13;
  hash = Math.imul(hash, 0xc2b2ae35);
  return (hash ^ (hash >>> 16)) >>> 0;
}

/** From 0 up to, but never, 1. */
export const fraction = (seed: Seed): number => stir(seed, 0x51ed) / 0x1_0000_0000;

/** From `low` up to `high`. */
export const between = (low: number, high: number, seed: Seed): number =>
  low + (high - low) * fraction(seed);

/** A whole number from 0 up to, but never, `count`. */
export const below = (count: number, seed: Seed): number => Math.floor(fraction(seed) * count);

export const pick = <T>(list: readonly T[], seed: Seed): T => list[below(list.length, seed)] as T;

/**
 * How big one thing is beside the others: a few are large, most are small.
 * The steps are those of a bell curve over the logarithm.
 */
const SIZES = [0.18, 0.3, 0.42, 0.53, 0.64, 0.76, 0.9, 1.05, 1.24, 1.5, 1.85, 2.4, 3.6];

export function sizeOf(seed: Seed): number {
  const at = fraction(seed) * (SIZES.length - 1);
  const low = Math.floor(at);
  const from = SIZES[low] as number;
  const to = SIZES[low + 1] as number;
  return from + (to - from) * (at - low);
}
