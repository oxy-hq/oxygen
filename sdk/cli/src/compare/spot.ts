/**
 * Every piece of text on a screen, each under an address that holds when the
 * screen is drawn again: the row it is in, named by the row's own words, and
 * its place inside that row.
 *
 * Nothing is known about the app. Two looks at a screen are put side by side by
 * these addresses, so a row that moved up the list is still the same row.
 * `page/spots.ts` reads them, in the page.
 */

export interface Spot {
  /** Where it is. The same in two looks when it is the same thing. */
  at: string;
  /** The words that name its row; `null` when it is in none, or the row says nothing. */
  row: string | null;
  /** The heading of its column, or `""`. */
  col: string;
  text: string;
  /** Its box on the screen, in CSS pixels. Zero wide when it cannot be seen. */
  x: number;
  y: number;
  width: number;
  height: number;
}

export const isSeen = (spot: Spot): boolean => spot.width > 0 && spot.height > 0;

/** `+0.9 pts` and `7 suppliers`: a number and what it counts. It is another text tomorrow, and names nothing. */
export const isAmount = (text: string): boolean =>
  /^[^\p{L}\d]*\d[\d.,]*\s?\p{L}+[^\p{L}\d]*$/u.test(text);

/** A sign, a currency and digits, or digits in brackets, which are negative in a ledger. */
const NUMBER = /(\()?\s*([-−])?\s*\p{Sc}?\s*(\d[\d,]*(?:\.\d+)?|\.\d+)(\s*%?\s*\))?/u;

/** The first number in a text: `from 3,522` is 3522, `−4.5%` is -4.5, `(1,200)` is -1200. */
export function numberIn(text: string): number | undefined {
  const [, open, minus, digits, close] = NUMBER.exec(text) ?? [];
  if (digits === undefined) return undefined;
  const size = Number(digits.replaceAll(",", ""));
  return minus !== undefined || (open !== undefined && close !== undefined) ? -size : size;
}
