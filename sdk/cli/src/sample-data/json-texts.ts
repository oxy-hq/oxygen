/** Values as texts, and the text of a column that holds JSON: the keys that the SQL reads out of it. */

import type { Column } from "./columns.js";
import type { Maker } from "./making.js";

type Held = Record<string, unknown>;

/** Any value as a text: a list or an object as its JSON. */
export const asText = (value: unknown): string =>
  typeof value === "string" ? value : JSON.stringify(value);

/** Puts `value` where the path says, `a.b` inside `a`. Places in a list are all the first one. */
function put(into: Held, path: string, value: unknown): void {
  const keys = path.split(".").map((key) => key.replace(/\[.*\]$/, "").replace(/^"|"$/g, ""));
  const last = keys.pop() as string;
  let at = into;
  for (const key of keys.filter(Boolean)) {
    at[key] = typeof at[key] === "object" ? at[key] : {};
    at = at[key] as Held;
  }
  if (last) at[last] = value;
}

/** What each key holds is made by `madeFor`, as if it were a column of its own. */
export function jsonMaker(column: Column, madeFor: (key: string) => Maker): Maker<string> {
  const keys = [...column.jsonKeys].sort().map((key) => ({ key, make: madeFor(key) }));
  return (row) => {
    const held: Held = {};
    for (const { key, make } of keys) put(held, key, make(row));
    return JSON.stringify(held);
  };
}
