/**
 * Reads every spot of the page it runs in (`src/compare/spot.ts` says what one
 * is). Runs in the page; `window.__oxySpots()` gives them to whoever opened it.
 */

import { isAmount, type Spot } from "../src/compare/spot.js";

declare global {
  interface Window {
    __oxySpots?: () => Spot[];
  }
}

const ROW = "tr,[role=row],li";
const SKIP = /^(?:SCRIPT|STYLE|NOSCRIPT|TEMPLATE)$/;
/** What is typed or chosen in it is no text of the page, though a person reads it there. */
const TYPED =
  "textarea,input:not([type=hidden],[type=password],[type=checkbox],[type=radio],[type=file],[type=image],[type=range],[type=color])";

interface Leaf {
  element: Element;
  text: string;
}

const squeezed = (text: string): string => text.replace(/\s+/g, " ").trim();

/** The text an element holds itself, not its children's: in a box what stands in it, or the hint. */
function ownText(element: Element): string {
  if (element instanceof HTMLSelectElement)
    return squeezed(element.selectedOptions[0]?.label ?? "");
  if (element.matches(TYPED)) {
    const { value, placeholder } = element as HTMLInputElement;
    return squeezed(value || placeholder);
  }
  let text = "";
  for (const node of element.childNodes) {
    if (node.nodeType === Node.TEXT_NODE) text += (node as Text).data;
  }
  return squeezed(text);
}

function leavesOf(root: Element): Leaf[] {
  const leaves: Leaf[] = [];
  for (const element of root.getElementsByTagName("*")) {
    if (SKIP.test(element.tagName)) continue;
    const text = ownText(element);
    if (text) leaves.push({ element, text });
  }
  return leaves;
}

/** `td2>div0>span1`: which child of its kind at each step, from `top` down. */
function placeIn(element: Element, top: Element): string {
  const steps: string[] = [];
  for (let at: Element | null = element; at && at !== top; at = at.parentElement) {
    let twins = 0;
    for (let twin = at.previousElementSibling; twin; twin = twin.previousElementSibling) {
      if (twin.tagName === at.tagName) twins += 1;
    }
    steps.unshift(at.tagName.toLowerCase() + twins);
  }
  return steps.join(">");
}

const hasWord = (text: string): boolean => /\p{L}{3,}/u.test(text) && !isAmount(text);
/** `from 3,522` and `5 to order` say something about a row; they do not name it. */
const saysANumber = (text: string): boolean => /(?:^|\s)[\d,.]+%?(?:\s|$)/.test(text);

/** What a row says, part by part: a table's cells, or the children of any other row. */
function partsOf(row: Element, leaves: Leaf[]): string[][] {
  const parts = new Map<Element, string[]>();
  for (const { element, text } of leaves) {
    let part = element;
    while (part.parentElement && part.parentElement !== row && part !== row) {
      part = part.parentElement;
    }
    parts.set(part, [...(parts.get(part) ?? []), text]);
  }
  return [...parts.values()];
}

const longest = (texts: string[]): string | undefined =>
  [...texts].sort((a, b) => b.length - a.length)[0];

/**
 * What to call a row: the longest words of its first part that no other row of
 * its list has. A row is titled at its start, and further on it may name a
 * supplier that happens to be nobody else's today.
 */
function nameOf(parts: string[][], rowsWith: Map<string, number>): string | undefined {
  const own = (text: string): boolean => hasWord(text) && rowsWith.get(text) === 1;
  for (const texts of parts) {
    const name = longest(texts.filter((text) => own(text) && !saysANumber(text)));
    if (name !== undefined) return name;
  }
  // All its plain words are shared: words with a number in them, or the rarest it has.
  const all = parts.flat();
  const rare = all.filter(hasWord).sort((a, b) => (rowsWith.get(a) ?? 0) - (rowsWith.get(b) ?? 0));
  return longest(all.filter(own)) ?? rare[0];
}

const CELL = "td,th,[role=cell],[role=gridcell],[role=rowheader],[role=columnheader]";
const TABLE = "table,[role=table],[role=grid],[role=treegrid]";

/** The list or table that a row is in: another one on the page may be of the same shops. */
const listOf = (row: Element): Element | null =>
  row.tagName === "LI" ? row.parentElement : (row.closest(TABLE) ?? row.parentElement);

/** Each row's name. Rows that share one are told apart by their order. */
function namesOf(leaves: Leaf[]): Map<Element, string | null> {
  const inRow = new Map<Element, Leaf[]>();
  for (const leaf of leaves) {
    const row = leaf.element.closest(ROW);
    if (row) inRow.set(row, [...(inRow.get(row) ?? []), leaf]);
  }
  /** For each list, in how many of its rows a text is. */
  const rowsWith = new Map<Element | null, Map<string, number>>();
  for (const [row, said] of inRow) {
    const times = rowsWith.get(listOf(row)) ?? new Map<string, number>();
    rowsWith.set(listOf(row), times);
    for (const text of new Set(said.map((leaf) => leaf.text))) {
      times.set(text, (times.get(text) ?? 0) + 1);
    }
  }
  const taken = new Map<string, number>();
  const names = new Map<Element, string | null>();
  for (const [row, said] of inRow) {
    const name = nameOf(partsOf(row, said), rowsWith.get(listOf(row)) ?? new Map());
    if (name === undefined) {
      names.set(row, null);
      continue;
    }
    const nth = (taken.get(name) ?? 0) + 1;
    taken.set(name, nth);
    names.set(row, nth === 1 ? name : `${name} #${nth}`);
  }
  return names;
}

/**
 * Gives the words over a cell: the lowest heading that stands straight above it,
 * whatever the rows of headings and what each of them spans. A cell across
 * several columns is under none of them.
 */
function headingReader(): (element: Element) => string {
  const read = new Map<Element, Array<{ text: string; box: DOMRect }>>();
  const headingsOf = (table: Element) => {
    const known = read.get(table);
    if (known) return known;
    const cells = [...table.querySelectorAll("thead th,[role=columnheader]")];
    const headings = cells
      .filter((cell) => cell.closest(TABLE) === table)
      .map((cell) => ({
        text: squeezed(cell.textContent ?? ""),
        box: cell.getBoundingClientRect()
      }));
    read.set(table, headings);
    return headings;
  };
  return (element) => {
    const cell = element.closest<HTMLTableCellElement>(CELL);
    const table = cell?.closest(TABLE);
    if (!cell || !table || cell.colSpan > 1) return "";
    const { x, width } = cell.getBoundingClientRect();
    // A cell that is not shown stands under nothing: its column is known by its number.
    if (width === 0) return headingsOf(table)[cell.cellIndex]?.text ?? "";
    const middle = x + width / 2;
    const over = headingsOf(table).filter(({ box }) => box.left <= middle && middle < box.right);
    return over.at(-1)?.text ?? "";
  };
}

export function readSpots(root: Element = document.body): Spot[] {
  const leaves = leavesOf(root);
  const names = namesOf(leaves);
  const headingOf = headingReader();
  return leaves.map(({ element, text }) => {
    const row = element.closest(ROW);
    const name = row ? (names.get(row) ?? null) : null;
    const place = placeIn(element, row && name ? row : root);
    const box = element.getBoundingClientRect();
    return {
      at: name ? `${name} :: ${place}` : place,
      row: name,
      col: headingOf(element),
      text,
      x: Math.round(box.x),
      y: Math.round(box.y),
      width: Math.round(box.width),
      height: Math.round(box.height)
    };
  });
}

window.__oxySpots = () => readSpots();
