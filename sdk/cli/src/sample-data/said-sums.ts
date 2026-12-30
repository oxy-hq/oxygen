/** What a column adds up in each row, where the data model says so in words. */

import type { Column, Columns } from "./columns.js";

/** `free + shelf transfer + held`, where it stands by itself and nothing more is done to it. */
const ADDED = /(?:^|[:;=] )(\w+(?: \w+)?(?: \+ \w+(?: \w+)?)+)(?![\w)]| [-+/*])/g;
/** `The part of held that waits for a move.` */
const PART_OF = /^(?:the |a )?part of (?:the )?`?(\w+)/i;

/**
 * The column that `term` stands for in what is said of `by`: the one whose name is most like that
 * one's. `held` is `hub_held_units` for `hub_all_units`, and not `shop_held_units`.
 */
function calledBy(term: string, by: Column, columns: Columns): Column | undefined {
  const name = `_${term.toLowerCase().replaceAll(" ", "_")}_`;
  const mine = new Set(by.name.split("_"));
  const alike = (one: Column): number =>
    one.name.split("_").filter((word) => mine.has(word)).length;
  return [...columns.values()]
    .filter((one) => one !== by && one.kind === "number" && `_${one.name}_`.includes(name))
    .sort((a, b) => alike(b) - alike(a) || a.name.length - b.name.length)[0];
}

/** The columns that `column` adds up; none where the model does not say. */
export function saidParts(column: Column, columns: Columns): Column[] {
  for (const [, sum = ""] of column.says.replaceAll("`", "").matchAll(ADDED)) {
    const terms = sum.split(" + ").map((term) => {
      // Of two words one may belong to the sentence: `shipped summed`.
      const tries = [term, ...term.split(" ")].map((one) => calledBy(one, column, columns));
      return tries.find((one) => one);
    });
    const parts = new Set(terms.flatMap((one) => one ?? []));
    if (parts.size === terms.length) return [...parts];
  }
  const parts = [...columns.values()].filter((one) => {
    const whole = one.kind === "number" ? one.says.match(PART_OF)?.[1] : undefined;
    return whole !== undefined && calledBy(whole, one, columns) === column;
  });
  return parts.length > 1 ? parts : [];
}
