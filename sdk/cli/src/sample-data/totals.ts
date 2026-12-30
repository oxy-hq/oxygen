/** Adds up the entries of a book for the rows of a table: by what a row is about, and by day. */

import type { Combination } from "./row-keys.js";

/** The entries of a book that fall together in the rows of a table. */
export interface Groups {
  keys: Combination[];
  /** The group of each entry. */
  of: Int32Array;
}

/** What is added up for a group between two days, both counted in. */
export type Total = (group: number, first: number, last: number) => number;

/** The entries by the parts of them that stand at `at`, in the order of their first one. */
export function groupsOf(entries: Combination[], at: number[]): Groups {
  const numbers = new Map<string, number>();
  const keys: Combination[] = [];
  const of = Int32Array.from(entries, (entry) => {
    const key = at.map((part) => entry[part] as number);
    const text = key.join();
    const known = numbers.get(text);
    if (known !== undefined) return known;
    numbers.set(text, keys.length);
    keys.push(key);
    return keys.length - 1;
  });
  return { keys, of };
}

/** The days a book covers: `span` of them from `since` on. */
export interface Span {
  since: number;
  span: number;
}

/** Sums up to each day, so that any stretch of days is one difference. */
export function addDays(cells: Float64Array, { keys, of }: Groups, { since, span }: Span): Total {
  const width = span + 1;
  const sums = new Float64Array(Math.max(keys.length, 1) * width);
  of.forEach((group, entry) => {
    for (let at = 0; at < span; at++) {
      const to = group * width + at + 1;
      sums[to] = (sums[to] as number) + (cells[entry * span + at] as number);
    }
  });
  for (let at = 1; at < sums.length; at++) {
    if (at % width !== 0) sums[at] = (sums[at] as number) + (sums[at - 1] as number);
  }
  const upTo = (group: number, day: number): number =>
    sums[group * width + Math.min(Math.max(day - since + 1, 0), span)] as number;
  return (group, first, last) => upTo(group, last) - upTo(group, first - 1);
}

/** Records of a group whose day is within the stretch. */
export function addRecords(cells: Float64Array, { keys, of }: Groups, days: Int32Array): Total {
  const members: number[][] = keys.map(() => []);
  of.forEach((group, entry) => {
    members[group]?.push(entry);
  });
  return (group, first, last) => {
    let sum = 0;
    for (const entry of members[group] ?? []) {
      const day = days[entry] as number;
      if (day >= first && day <= last) sum += cells[entry] as number;
    }
    return sum;
  };
}
