/** What makes two calls of a page the same question. */

import type { DataCall } from "./calls.js";

/** The order of keys in a body does not make it another question. */
function settled(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(settled);
  if (typeof value !== "object" || value === null) return value;
  return Object.fromEntries(
    Object.entries(value)
      .sort(([a], [b]) => (a < b ? -1 : 1))
      .map(([key, inner]) => [key, settled(inner)])
  );
}

/** One question: what was asked, of whom, whatever the order of its parts. */
export const questionOf = ({ kind, name, query, body }: DataCall): string =>
  JSON.stringify([kind, name, query, settled(body)]);
