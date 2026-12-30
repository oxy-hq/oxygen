/**
 * What is read from an open page while the AI uses it. The AI is given none of
 * it: it gets the picture, as a person does.
 *
 * EACH FUNCTION HERE RUNS IN THE PAGE. Playwright sends it as source text, so it
 * uses nothing from outside itself. This package compiles without the DOM's
 * types; the interfaces name the little of the page that is touched.
 */

/** A part of the screen, in CSS pixels. */
export interface Box {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface OnScreen extends Box {
  text: string;
}

interface Element {
  nodeName: string;
  type?: string;
  value?: string;
  placeholder?: string;
  textContent: string | null;
  options?: ArrayLike<{ label: string; disabled: boolean }>;
  selectedIndex?: number;
  getBoundingClientRect(): Box;
  closest(selector: string): Element | null;
  querySelector(selector: string): Element | null;
  focus(): void;
}

interface PageWindow {
  innerWidth: number;
  innerHeight: number;
  document: {
    body: object;
    createTreeWalker(root: object, whatToShow: number): { nextNode(): Element | null };
    elementFromPoint(x: number, y: number): Element | null;
    createRange(): { selectNodeContents(node: object): void; getBoundingClientRect(): Box };
  };
}

/**
 * The words in view, so that a report can mark the ones a point is about: each
 * piece of text, and all that is in each element. So a sentence is found as a
 * whole, whatever stands bold in it, and a number without the words beside it.
 */
export function textsInView(): OnScreen[] {
  const { document, innerWidth, innerHeight } = globalThis as unknown as PageWindow;
  const [longest, elementsAndTexts] = [300, 5];
  const inField = ({ options, selectedIndex = 0, value, placeholder }: Element) =>
    options ? options[selectedIndex]?.label : value || placeholder;
  const range = document.createRange();
  const walker = document.createTreeWalker(document.body, elementsAndTexts);
  const seen: OnScreen[] = [];
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    const isField = /^(?:INPUT|TEXTAREA|SELECT)$/.test(node.nodeName);
    const words = (isField ? inField(node) : node.textContent) ?? "";
    const text = words.replace(/\s+/g, " ").trim();
    if (text === "" || text.length > longest) continue;
    range.selectNodeContents(node);
    const { x, y, width, height } = (isField ? node : range).getBoundingClientRect();
    const [across, down] = [x + width / 2, y + height / 2];
    const isInView = across > 0 && down > 0 && across < innerWidth && down < innerHeight;
    if (isInView && width > 0 && height > 0) seen.push({ text, x, y, width, height });
  }
  return seen;
}

/**
 * What the machine itself opens at a place: the choices of a list, or a
 * calendar; `null` for anything else. It gets the focus, as a press gives it.
 */
export function opensAt([x, y]: [number, number]): string[] | "a calendar" | null {
  const { document } = globalThis as unknown as PageWindow;
  const at = document.elementFromPoint(x, y);
  const field =
    at?.closest("select,input") ?? at?.closest("label")?.querySelector("select,input") ?? null;
  const isDate = /^(?:date|month|week|time|datetime-local)$/.test(field?.type ?? "");
  if (!field || !(field.options || isDate)) return null;
  field.focus();
  if (isDate) return "a calendar";
  const choices = Array.from(field.options ?? []).filter(({ disabled }) => !disabled);
  return choices.map(({ label }) => label.trim());
}
