/** The name that was most likely meant, for one that does not exist. */

import { editDistance } from "../../util/suggest.js";

const wordsOf = (name: string): string[] =>
  name
    .toLowerCase()
    .split(/[^a-z0-9]+/)
    .filter(Boolean);

/** How far two names are apart; `undefined` when they have too little in common. */
function apart(asked: string, name: string): number | undefined {
  const typo = editDistance(asked.toLowerCase(), name.toLowerCase());
  if (typo <= (asked.length <= 4 ? 1 : 2)) return typo / 10;
  const [a, b] = [new Set(wordsOf(asked)), new Set(wordsOf(name))];
  const shared = [...a].filter((word) => b.has(word)).length;
  const all = new Set([...a, ...b]).size;
  // All the words of one in the other, or most of the words of both.
  const within = shared === Math.min(a.size, b.size);
  return shared > 0 && (within || shared / all >= 0.5) ? 1 + all - shared : undefined;
}

/** The nearest of `names`; the first of them where two are as near. */
export function nearest(asked: string, names: Iterable<string>): string | undefined {
  let best: { name: string; distance: number } | undefined;
  for (const name of names) {
    const distance = apart(asked, name);
    if (distance !== undefined && distance < (best?.distance ?? Number.POSITIVE_INFINITY)) {
      best = { name, distance };
    }
  }
  return best?.name;
}
