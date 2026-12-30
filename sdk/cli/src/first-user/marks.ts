/**
 * Where on a picture the words of a point are.
 *
 * The AI says what it saw and about where. The page's own words of that moment
 * say whether they were there, and exactly where: a mark that is a little off
 * makes a true point look wrong.
 */

import type { Box, OnScreen } from "./in-page.js";
import type { SeenThere } from "./prompts.js";

export interface Mark extends Box {
  /** The page had these words there. Without them the mark is where the AI pointed. */
  isThere: boolean;
}

/** Half the width of a mark where no words were found. */
const ROUGH = 28;

/** Without spaces, which a page draws where its text has none. */
const plain = (text: string): string => text.toLowerCase().replace(/["'“”‘’…\s]/g, "");

/** The smallest box around all of `boxes`. */
export function around(boxes: Box[]): Box {
  const x = Math.min(...boxes.map((box) => box.x));
  const y = Math.min(...boxes.map((box) => box.y));
  const right = Math.max(...boxes.map((box) => box.x + box.width));
  const bottom = Math.max(...boxes.map((box) => box.y + box.height));
  return { x, y, width: right - x, height: bottom - y };
}

export function markFor(texts: OnScreen[], { text, x, y }: SeenThere): Mark {
  const quote = plain(text);
  const exact = texts.filter((one) => plain(one.text) === quote);
  const found = exact.length > 0 ? exact : texts.filter((one) => plain(one.text).includes(quote));
  // From the place to the box; 0 inside it.
  const distance = (box: Box) =>
    Math.max(box.x - x, 0, x - box.x - box.width) + Math.max(box.y - y, 0, y - box.y - box.height);
  const size = (box: Box) => box.width * box.height;
  const [best] = found.sort((a, b) => distance(a) - distance(b) || size(a) - size(b));
  if (best) return { ...around([best]), isThere: true };
  return { x: x - ROUGH, y: y - ROUGH, width: ROUGH * 2, height: ROUGH * 2, isThere: false };
}
