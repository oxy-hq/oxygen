/**
 * What `oxyc compare` needs to know of a screen besides its texts: where its
 * links go, how tall it is, and which of its parts are not open yet. Runs in
 * the page.
 *
 * Only what a page itself marks as a switch between views is one: tabs, a list, or
 * a row of buttons of which exactly one is on. Any other button may do something.
 */

import type { Folds, Link, PageParts, Switch } from "../src/compare/shapes.js";
import type { Spot } from "../src/compare/spot.js";
import { FRAME as CONTROLS } from "./press/things.js";

declare global {
  interface Window {
    __oxyParts?: PageParts;
  }
}

/** The platform's frame around every app. It is not the app's, and the same for both versions. */
const FRAME = ".oxy-topbar,.oxy-rail,.oxy-navsheet,.oxy-shell__scrim,.oxy-phone-tabbar";
/** What in it is the platform's own. An app may put a list of shops into the bar, or a menu of its screens. */
const PLATFORM = `${CONTROLS},.oxy-modeswitch,.oxy-phone-tabbar`;
const ROW = "tr,[role=row],li";

const squeezed = (text: string | null): string => (text ?? "").replace(/\s+/g, " ").trim();

const isShown = (element: Element): boolean => {
  const box = element.getBoundingClientRect();
  return box.width > 0 && box.height > 0;
};

/** The texts in an element that are on the screen, one by one, and where each is. */
function textsIn(element: Element): Array<{ text: string; box: DOMRect }> {
  const texts: ReturnType<typeof textsIn> = [];
  const nodes = document.createTreeWalker(element, NodeFilter.SHOW_TEXT);
  const range = document.createRange();
  while (nodes.nextNode()) {
    range.selectNodeContents(nodes.currentNode);
    const box = range.getBoundingClientRect();
    if (box.width > 0) texts.push({ text: nodes.currentNode.nodeValue ?? "", box });
  }
  return texts;
}

/** All of those texts as a person reads them: `Open PO` and an `s` right after it are one word. */
function wordsIn(element: Element): string {
  if (element instanceof HTMLOptionElement) return element.label;
  let words = "";
  let before: DOMRect | undefined;
  for (const { text, box } of textsIn(element)) {
    const isNext = before && box.top < before.bottom && box.left - before.right < 1;
    words += isNext ? text : ` ${text}`;
    before = box;
  }
  return squeezed(words);
}

const labelOf = (element: Element): string =>
  (wordsIn(element) || squeezed(element.getAttribute("aria-label"))).slice(0, 80);

/** The controls handed out last, by their number. */
let handed: Element[] = [];

const hand = (element: Element): number => handed.push(element) - 1;

const controls = (selector: string, leftOut = FRAME): Element[] =>
  [...document.querySelectorAll(selector)].filter(
    (element) =>
      isShown(element) &&
      // What is there only under the pointer does something to a row, and shows nothing more of it.
      element.checkVisibility({ opacityProperty: true }) &&
      !(element as HTMLButtonElement).disabled &&
      // A link opens a screen: those are opened by their address.
      !element.closest(`${leftOut},a[href],form`)
  );

/** The class of the one that is on, on a page that says it no other way: `tab active`, `is-on`. */
const ON = /^(?:is-)?(?:active|selected|current|on)$|(?:--|__|-)(?:active|selected|current)$/;

function isOn(element: Element): boolean {
  if (element instanceof HTMLOptionElement) return element.selected;
  const said = ["aria-selected", "aria-pressed", "aria-checked"].map((name) =>
    element.getAttribute(name)
  );
  return said.some((value) => value !== null)
    ? said.includes("true")
    : [...element.classList].some((name) => ON.test(name));
}

/** Whether something lies over it, so that nobody can press it. Below the window there is nothing. */
function isCovered(control: Element): boolean {
  const element = control.closest("select") ?? control;
  const { left, top, width, height } = element.getBoundingClientRect();
  const over = document.elementFromPoint(left + width / 2, top + height / 2);
  return over !== null && !element.contains(over) && !over.contains(element);
}

/** The nearest element around `element` that holds another of the same kind. */
function groupOf(element: Element, selector: string): Element | null {
  let at = element.parentElement;
  while (at && at.querySelectorAll(selector).length < 2) at = at.parentElement;
  return element.closest("[role=tablist],[role=radiogroup]") ?? at;
}

/** A button that says nothing of what it is. */
const PLAIN = "button[class]:not([role],[aria-pressed],[aria-expanded],[aria-haspopup])";

/** The first of those beside it that are written as it is, but for the class that says which is on. */
function firstAlike(element: Element): Element {
  const own = ({ tagName, classList }: Element): string =>
    [tagName, ...[...classList].filter((name) => !ON.test(name)).sort()].join(" ");
  const beside = [...(element.parentElement?.children ?? [])];
  return beside.find((other) => own(other) === own(element)) ?? element;
}

/** The heading of the smallest box around it that has one. */
function headingOver(element: Element | undefined): string {
  for (let at = element?.parentElement; at; at = at.parentElement) {
    const heading = at.querySelector("h1,h2,h3,h4,h5,h6,[role=heading]");
    if (heading) return labelOf(heading);
  }
  return "";
}

/** What opens a menu. In the frame, that is where an app's screens are that have no room. */
const MENU = "[aria-haspopup=menu],nav [aria-expanded=false],header [aria-expanded=false]";

/**
 * The switches of which exactly one is on: pressing another shows another view.
 * Then each menu, by itself; one in a row is for that row alone.
 */
function switches(): Switch[][] {
  toTop();
  handed = [];
  const groups = new Map<Element, Element[]>();
  for (const selector of ["[role=tab]", "[role=radio]", "button[aria-pressed]", PLAIN]) {
    for (const element of controls(selector)) {
      const group = selector === PLAIN ? firstAlike(element) : groupOf(element, selector);
      // One in every row is an answer to give, and not a view to open.
      if (!group || element.closest(ROW)) continue;
      groups.set(group, [...(groups.get(group) ?? []), element]);
    }
  }
  for (const list of lists()) groups.set(list, choicesOf(list).slice(0, MOST_CHOICES));
  // Those that all lie behind a sheet are of the screen under it.
  const views = [...groups.values()].filter(
    (all) => all.length > 1 && all.filter(isOn).length === 1 && !all.every(isCovered)
  );
  const menus = controls(MENU, ROW).map((one) => [one]);
  return [...views, ...menus].map((all) => {
    const card = headingOver(all[0]);
    return all.map((one) => ({ label: labelOf(one), on: isOn(one), id: hand(one), card }));
  });
}

const SHOWS_MORE =
  /^(?:show|see|view|load)\b.*(?:\bmore\b|\ball\b|\d|\btable\b)|^\+?\s?\d+ more\b/i;

const showsMore = (element: Element): boolean =>
  SHOWS_MORE.test(labelOf(element)) && !isOn(element);

const isShut = (element: Element): boolean =>
  element.getAttribute("aria-expanded") === "false" ||
  (element.tagName === "SUMMARY" && element.closest("details:not([open])") !== null);

/** Pressed on this page before: what is shut again since then opens over the page, as a hint does. */
const pressed = new WeakSet<Element>();

const lists = () => controls("select:not([multiple])", `${PLATFORM},${ROW}`);
/** First the one that is on, as `Pick a shop`, which nobody can take. Of many weeks or items the next few show what a change does. */
const choicesOf = (list: Element): Element[] =>
  [...list.querySelectorAll("option:enabled,option:checked")].sort(
    (a, b) => Number(isOn(b)) - Number(isOn(a))
  );
const MOST_CHOICES = 3;
const NEXT = /^(?:next|older)\b|^[›»→]$/i;

/** What a press may show more of, or do: a menu, a list of the app's own making, `Next`, a row that the pointer changes over. */
const others = (): Element[] => [
  ...controls(MENU, `${PLATFORM},${ROW}`),
  ...lists().filter((list) => choicesOf(list).length > MOST_CHOICES),
  ...controls("[role=combobox],[aria-haspopup=listbox]", `${FRAME},${ROW}`),
  ...controls("button,[role=button]").filter((element) => NEXT.test(labelOf(element))),
  ...controls(ROW, `${FRAME},nav`).filter((row) => getComputedStyle(row).cursor === "pointer")
];

/** `Show 12 more`, and sections that are shut. What a row of a list unfolds is only counted, and so are the `others`. */
function folds(): Folds {
  handed = [];
  const all = controls("button,summary,[role=button],[aria-expanded]").filter(
    (element) =>
      !element.matches("[aria-haspopup]") &&
      !element.closest("nav,header") &&
      (showsMore(element) || isShut(element))
  );
  const toPress = all.filter(
    (element) => !element.closest(ROW) && (showsMore(element) || !pressed.has(element))
  );
  const places = new Set([...all, ...others()].map((element) => element.closest(ROW) ?? element));
  return { ids: toPress.map(hand), all: places.size };
}

/** What lies over a page: menus, hints, sheets. */
const LAYERS = "dialog[open],[role=dialog],[role=menu],[role=listbox],[role=tooltip]";

/** A name, and not a count beside one or a letter in place of a picture. */
const isName = (text: string): boolean => /\p{L}{2}/u.test(text) && !/^\p{Lu}{2,3}$/u.test(text);

const SCREEN_HASH = /^#!?\//;

/** `Skip to content`, for the keyboard, goes to a place on the page it is on. */
const staysHere = ({ hash, pathname, search }: HTMLAnchorElement): boolean =>
  hash !== "" &&
  !SCREEN_HASH.test(hash) &&
  pathname + search === location.pathname + location.search;

function links(): Link[] {
  return [...document.querySelectorAll<HTMLAnchorElement>("a[href]")]
    .filter((link) => link.origin === location.origin && !link.hasAttribute("download"))
    .filter((link) => !staysHere(link))
    .map((link) => ({
      path: link.pathname + link.search + (SCREEN_HASH.test(link.hash) ? link.hash : ""),
      // A link may be a whole card, which says its name first.
      label: squeezed(
        textsIn(link).find(({ text }) => isName(squeezed(text)))?.text ??
          link.getAttribute("aria-label")
      ),
      nav: link.closest(`nav,header,[role=navigation],[role=tablist],${FRAME}`) !== null
    }));
}

/** What scrolls for itself and fills much of the window is the page's own body. */
const bodies = (): Element[] =>
  [...document.querySelectorAll("*")].filter(
    (element) =>
      element.scrollHeight > element.clientHeight &&
      element.clientHeight >= window.innerHeight / 3 &&
      /auto|scroll/.test(getComputedStyle(element).overflowY)
  );

/** How tall the window would have to be for nothing to be left below its edge. */
function height(): number {
  const page = document.documentElement.scrollHeight - window.innerHeight;
  const hidden = bodies().map((body) => body.scrollHeight - body.clientHeight);
  return window.innerHeight + Math.max(0, page, ...hidden);
}

/** An app may go down to what its address names: every place is told from the top of the page. */
function toTop(): void {
  for (const body of [window, ...bodies()]) {
    body.scrollTo({ top: 0, left: 0, behavior: "instant" });
  }
}

/** What is in a box of a pixel is for a screen reader only, or in a section that is shut. */
const isUnseen = (element: HTMLElement): boolean => {
  const { width, height: tall } = element.getBoundingClientRect();
  return Math.min(width, tall) <= 1.5 && /hidden|clip/.test(getComputedStyle(element).overflow);
};

/** Every text a person sees on the page, all from the same moment. */
function read(): Spot[] {
  toTop();
  const headings = new Map(
    [...document.querySelectorAll("thead th,[role=columnheader]")].map((heading) => [
      squeezed(heading.textContent),
      wordsIn(heading)
    ])
  );
  const unseen = [...document.body.querySelectorAll<HTMLElement>("*")]
    .filter(isUnseen)
    .map((element) => ({ style: element.style, was: element.style.display }));
  for (const { style } of unseen) style.display = "none";
  const spots = window.__oxySpots?.() ?? [];
  for (const { style, was } of unseen) style.display = was;
  return spots.map((spot) => ({ ...spot, col: headings.get(spot.col) || spot.col }));
}

/** On a picture, what moves once has arrived, what moves on and on has not begun, and no caret blinks. */
function still(): void {
  toTop();
  document.documentElement.style.setProperty("caret-color", "transparent", "important");
  for (const animation of document.getAnimations()) {
    if (animation.effect?.getComputedTiming().endTime === Number.POSITIVE_INFINITY) {
      animation.cancel();
    } else if (animation.playbackRate !== 0) animation.finish();
  }
}

window.__oxyParts = {
  // Such a task is run when no other one is left. An idle callback may wait for seconds.
  idle: () => scheduler.postTask(() => undefined, { priority: "background" }),
  read,
  switches,
  folds,
  control: (id) => {
    const element = handed[id];
    if (!element || isCovered(element)) return undefined;
    pressed.add(element);
    return element;
  },
  layers: () => [...document.querySelectorAll(LAYERS)].filter(isShown).length,
  links,
  height,
  still
};
