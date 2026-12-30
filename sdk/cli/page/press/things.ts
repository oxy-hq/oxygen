/** The things on a page that a hand can press or fill: what each is called, and how it is made. */

import type { Control } from "../../src/demo/press/parts.js";

/** The platform's own controls around every app. What an app puts between them is its own. */
export const FRAME =
  ".oxy-rail,.oxy-navsheet,.oxy-navsheet-trigger,.oxy-shell__scrim,.oxy-breadcrumb,.oxy-clock," +
  ".oxy-today-anchor,.oxy-askbtn,.oxy-updatepill,oxyc-made-up";
/** On or off by itself. */
const TOGGLE = "[type=checkbox],[role=checkbox],[role=switch],[role=menuitemcheckbox]";
const BOX = `${TOGGLE},[type=radio],[role=radio],[role=menuitemradio],[aria-pressed]`;
const PRESSED = "[type=button],[type=submit],[type=reset],[type=image],[type=file]";
/** Takes only what is in the list that it opens, and is pressed for that. */
const PICKS = "[role=combobox],[aria-autocomplete]";
const FIELD = `input:not(${PRESSED},${PICKS},[type=checkbox],[type=radio]),select,textarea`;
const MENU = "[role=tab],[role^=menuitem]";
export const CONTROL =
  `a[href],button,summary,[aria-expanded],${PRESSED},${PICKS},${BOX},${FIELD},${MENU},` +
  "[role=button],[role=link],[role=option]";
const LINK = "a[href]:not([href=''],[href='#'],[href^='javascript:'])";
const OFF = ":disabled,[aria-disabled=true],[aria-busy=true],[inert],[inert] *,[readonly]";
const ROW = "tr,li,[role=row],[role=listitem]";
const DIALOG = "dialog,[role=dialog],[role=alertdialog]";
/** Nothing under it can be pressed, nor found by a screen reader. */
const MODAL = "dialog:modal,[aria-modal=true],[aria-hidden=true]~[role=dialog]";
const HEADING = "h1,h2,h3,h4,h5,h6,[role=heading],legend,caption";

const SENDS =
  /^(?:save|submit|add|create|update|apply|send|confirm|post|set|log|record|request|place|book|publish|approve|import|start|finish|next$|continue|ok|yes)\b/i;
/** What takes something away, or shuts the place it is in: pressed after all the rest. */
const COMES_LAST =
  /\b(?:delete|remove|clear|reset|sign ?out|log ?out|discard|archive|void|unlink|disconnect|revoke|deactivate|erase|reject)\b|^not\b|^(?:cancel|close|back|dismiss|no|[×✕✖x←])$/i;

const squeezed = (text?: string | null): string => (text ?? "").replace(/\s+/g, " ").trim();
const unnumbered = (text: string): string => squeezed(text.replace(/\d[\d.,]*/g, "#"));

/** What an element says, line by line, as a person sees it. */
export const lines = (element?: Element | null): string[] =>
  // biome-ignore lint/performance/useDomNodeTextContent: only what a person sees counts
  ((element as HTMLElement)?.innerText ?? "").split(/\n|\t/).map(squeezed).filter(Boolean);

const isShown = (one?: Element | null): boolean =>
  !!one?.checkVisibility({ visibilityProperty: true }) && one.getBoundingClientRect().height > 2;

/** What a hand presses: the thing itself, or the label of a box that is drawn another way. */
export function handOf(element?: Element): Element | null | undefined {
  const label = (element as HTMLInputElement)?.labels?.[0] ?? element?.closest("label");
  return [element, label].find(isShown);
}

/** The first words around a thing that has none of its own. */
const nearTo = ({ parentElement: at }: Element): string | undefined =>
  at ? (lines(at)[0] ?? nearTo(at)) : undefined;

/** What a thing is called, the surest way first. */
export function labelOf(element: Element): string {
  const { labels, placeholder, title, value } = element as HTMLInputElement;
  const isTyped = element.matches("input,select,textarea");
  const by = document.getElementById(element.getAttribute("aria-labelledby") ?? "");
  const said = [element.ariaLabel, lines(by)[0], lines(isTyped ? labels?.[0] : element)[0]];
  const picture = element.querySelector("img[alt],svg title");
  const drawn = [title, picture?.getAttribute("alt"), picture?.textContent];
  const last = element.matches(PRESSED) ? value : isTyped && nearTo(element);
  return squeezed([...said, placeholder, ...drawn, last || ""].find(squeezed)).slice(0, 60);
}

/** How a thing is made: what it is, and what it is in. */
const makeOf = (at: Element | null, deep = 12): string =>
  at && deep ? `${at.role ?? at.tagName}<${makeOf(at.parentElement, deep - 1)}` : "";

function stateOf(one: Element): string {
  const { checked, value, selectedOptions } = one as HTMLInputElement & HTMLSelectElement;
  // A choice is known by its words: nobody sees what it stands for.
  if (one.matches(FIELD)) return value && (selectedOptions?.[0]?.label ?? value);
  return one.ariaChecked ?? one.ariaPressed ?? one.ariaSelected ?? String(checked ?? "");
}

const isHand = (at: Element | null): boolean => !!at && getComputedStyle(at).cursor === "pointer";
/** Something that only its pointer says can be pressed: a whole row or card. */
const isOpenedWhole = (one: Element): boolean =>
  isHand(one) && !isHand(one.parentElement) && !one.closest(`${CONTROL},label`);

const KINDS = { field: FIELD, box: BOX, tab: "[role=tab]", link: LINK };
const kindOf = (one: Element): Control["kind"] =>
  (["field", "box", "tab", "link"] as const).find((kind) => one.matches(KINDS[kind])) ?? "button";

/** Everything that was handed out, by its number. */
const things: Element[] = [];

export const thing = (id: number): Element | undefined => things[id];

/** What of a kind is shown, in the order of the page: looked for once in every list. */
let kinds: Record<string, Element[]> = {};
const shown = (what: string): Element[] =>
  (kinds[what] ??= [...document.querySelectorAll(what)].filter(isShown));
/** As much of that as stands before `element`, and does not hold it. */
const before = (element: Element, what: string): Element[] =>
  shown(what).filter((one) => one.compareDocumentPosition(element) === 4);

const headingOf = (element: Element): string => lines(before(element, HEADING).at(-1))[0] ?? "";

export const isSearch = (one: Element): boolean =>
  one.matches("[type=search]") || /search|find|filter/i.test(labelOf(one));

const isSender = (one: Element): boolean =>
  SENDS.test(labelOf(one)) || one.matches("form [type=submit],form button:not([type])");

/** The fields a button may send off: in its form or row, or else under the same heading. */
export function fieldsAround(button: Element): Element[] {
  const place = button.closest(`form,${DIALOG},${ROW}`);
  const isNear = (field: Element) => place !== null || headingOf(field) === headingOf(button);
  const isOpen = (field: Element) => isShown(field) && !field.matches(OFF) && !isSearch(field);
  const fields = isSender(button) ? (place ?? document).querySelectorAll(FIELD) : [];
  return [...fields].filter((field) => isOpen(field) && isNear(field));
}

/** The row a thing is in, by the first words in it that are not its own, nor the time of day. */
function rowOf(element: Element, label: string): string {
  const own = [label, ...lines(element)];
  const others = lines(element.parentElement?.closest(ROW)).filter((line) => !own.includes(line));
  return others.find((line) => /^(?!\d+:\d\d).*\p{L}/u.test(line)) ?? "";
}

/** How a thing is made: what it is, what it is in, and under which open tabs it first showed. */
function likeOf(element: Element & { oxycLike?: string }, kind: string): string {
  const open = before(element, "[role=tab][aria-selected=true]");
  const tabs = open.filter((tab) => tab.parentElement !== element.parentElement).map(labelOf);
  // What stays when another tab opens, such as a tool bar, is still the same thing.
  element.oxycLike ??= `${kind}<${makeOf(element)}${tabs.join()}`;
  return element.oxycLike;
}

/** What is filled in or chosen comes first, then what sends that off, and what takes away last. */
function turnOf(element: Element, kind: Control["kind"], label: string): number {
  // What lies under a dialog waits for that.
  const over = shown(DIALOG).at(-1) ?? element;
  const later = over.contains(element) ? 0 : over.matches(MODAL) ? 90 : 9;
  if (COMES_LAST.test(label)) return later + 4;
  // Another tab takes away what is under this one.
  return later + { field: 0, box: 0, tab: 3, link: 1, button: isSender(element) ? 2 : 1 }[kind];
}

function controlOf(element: Element, alike: Map<string, number>): Control {
  const [label, kind, state] = [labelOf(element), kindOf(element), stateOf(element)];
  const [row, like] = [rowOf(element, label), likeOf(element, kind)];
  const isAround = element.closest("nav,header,aside") && !element.closest(`main,${DIALOG}`);
  const under = isAround ? "all screens" : unnumbered(headingOf(element));
  // What has no name is known by its picture.
  const says = unnumbered(label.replace(row, "") || element.innerHTML.slice(0, 400));
  const own = [like, under, says].join(" ");
  alike.set(own, 1 + (alike.get(own) ?? 0));
  const { href } = element as HTMLAnchorElement;
  const isOn = state === "true" || href === location.href || element.ariaCurrent === "page";
  const id = things.includes(element) ? things.indexOf(element) : things.push(element) - 1;
  const made = { id, kind, like, says, under, state, off: element.matches(OFF) };
  return {
    ...made,
    key: `${own} ${alike.get(own)}`,
    name: (label || `a ${kind} without a name`) + (row && ` (in the row “${row}”)`),
    // A link leads to a screen that has its own turn, and a row is one of many.
    worth: kind === "link" ? 1 : element.matches(MENU) ? 24 : element.closest(ROW) ? 4 : 8,
    chosen: isOn && !element.matches(TOGGLE),
    turn: turnOf(element, kind, label),
    href: kind === "link" ? href : undefined
  };
}

/** All of them. What only stands around a button, to show a hint, is not one more. */
export function list(): Control[] {
  const alike = new Map<string, number>();
  kinds = {};
  return [...document.body.querySelectorAll("*")]
    .filter((one) => one.matches(CONTROL) || isOpenedWhole(one))
    .filter((one) => !one.closest(FRAME) && handOf(one))
    .filter((one) => one.textContent !== (one.querySelector(CONTROL)?.textContent || null))
    .map((one) => controlOf(one, alike));
}
