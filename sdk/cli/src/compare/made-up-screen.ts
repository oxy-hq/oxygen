/** Made-up screens for the tests: a page's texts as `page/spots.ts` reads them. */

import type { Spot } from "./spot.js";

const LINE = 20;

/** One text outside a list, at a place in the page such as `main0>div1>span0`. */
export const textAt = (at: string, text: string, y = 0, x = 0): Spot => ({
  at,
  row: null,
  col: "",
  text,
  x,
  y,
  width: text.length * 8,
  height: LINE
});

/** Cards below each other, each of a few lines, as a title and then a label beside its number. */
export function cardsOf(cards: string[][][], tag = "section"): Spot[] {
  const top = (card: number) => cards.slice(0, card).flat().length * LINE + card * 30;
  return cards.flatMap((lines, card) =>
    lines.flatMap((texts, line) =>
      texts.map((text, at) => {
        const x = texts.slice(0, at).join(" ").length * 8 + at * 8;
        const place = line === 0 && texts.length === 1 ? "h30" : `p${line}>b${at}`;
        return textAt(`main0>${tag}${card}>${place}`, text, top(card) + line * LINE, x);
      })
    )
  );
}

/** What each cell of a row says, by its heading; a list when it says several things. */
export type Cells = Record<string, string | string[]>;

/** A table with its headings, each row named as the page names it: by its first words. */
export function tableOf(rows: Cells[], top = 100): Spot[] {
  const headings = [...new Set(rows.flatMap((row) => Object.keys(row)))];
  const cell = (row: string, col: string, text: string, place: string, line: number): Spot => ({
    ...textAt(`${row} :: ${place}`, text, top + line * LINE, headings.indexOf(col) * 100),
    row,
    col
  });
  const seen = new Map<string, number>();
  return [
    ...headings.map((heading, at) => cell(headings.join(" "), heading, heading, `th${at}`, 0)),
    ...rows.flatMap((row, line) => {
      const first = [Object.values(row)[0] ?? ""].flat()[0] ?? "";
      const nth = (seen.get(first) ?? 0) + 1;
      seen.set(first, nth);
      const name = nth === 1 ? first : `${first} #${nth}`;
      return Object.entries(row).flatMap(([heading, said]) =>
        [said].flat().map((text, at) => {
          const place = `td${headings.indexOf(heading)}>span${at}`;
          return cell(name, heading, text, place, line + 1);
        })
      );
    })
  ];
}
