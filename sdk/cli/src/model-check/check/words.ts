/** Small pieces of text that the report at the terminal and the picture have in common. */

import { posix } from "node:path";
import type { Spot } from "../asks/read-app.js";

const MOST_NAMES = 3;

/** `1 view`, `2 views` */
export const count = (many: number, one: string, more = `${one}s`): string =>
  `${many} ${many === 1 ? one : more}`;

/** `a, b and 3 more` */
export function some(names: readonly string[], most = MOST_NAMES): string {
  // "and 1 more" is no shorter than the name itself.
  const shown = names.length <= most + 1 ? names : names.slice(0, most);
  const rest = names.length - shown.length;
  return shown.join(", ") + (rest > 0 ? ` and ${rest} more` : "");
}

/** The field without its view: `orders.units` is `units`. */
export const fieldOf = (name: string): string => name.slice(name.indexOf(".") + 1);

/** The view of a field, or nothing when none is named. */
export const viewOf = (name: string): string => name.slice(0, Math.max(name.indexOf("."), 0));

/** What to call the part of an app that a place belongs to: its screens, else its file. */
export const partsOf = ({ screens, path }: Spot): string[] =>
  screens.length > 0 ? screens : [posix.basename(path)];

export const onlyOnce = <T>(items: Iterable<T>): T[] => [...new Set(items)];

/** Items that have the same key, in the order of their first. */
export function together<T, K>(items: Iterable<T>, keyOf: (item: T) => K): Map<K, T[]> {
  const groups = new Map<K, T[]>();
  for (const item of items) {
    const key = keyOf(item);
    const known = groups.get(key);
    if (known) known.push(item);
    else groups.set(key, [item]);
  }
  return groups;
}
