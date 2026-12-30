/**
 * The picture of `oxyc model check --open`: what changed in the data model, the
 * fields it moves, and the screens that read them. A press lights one path and
 * fades the rest. Everything it shows is in the page itself.
 */

import { type Lit, litBy, type Picked } from "../src/model-check/picture/lit.js";
import { type PictureData, STATES, type State } from "../src/model-check/picture/shape.js";
import { h } from "./compare/dom.js";
import { appCard, causeCard, type Press, viewCard } from "./model-picture/cards.js";
import { Lines } from "./model-picture/lines.js";

const data = JSON.parse(document.getElementById("found")?.textContent ?? "{}") as PictureData;

const WORDS: Record<State, string> = {
  fails: "will fail",
  moved: "a number you changed",
  new: "only this branch has it"
};

/** The reader's own choice of light or dark, over the machine's. */
function turnLights(): void {
  const root = document.documentElement;
  const isDark =
    root.dataset.theme === "dark" ||
    (root.dataset.theme === undefined && matchMedia("(prefers-color-scheme: dark)").matches);
  root.dataset.theme = isDark ? "light" : "dark";
}

function top(): HTMLElement {
  const states = new Set(data.views.flatMap(({ rows }) => rows.map(({ state }) => state)));
  const shown = STATES.filter((state) => states.has(state));
  return h(
    "header",
    { class: "top" },
    h(
      "div",
      {},
      h("h1", {}, data.title),
      h("p", {}, data.facts),
      h("div", { class: "key" }, ...shown.map((state) => h("span", { class: state }, WORDS[state])))
    ),
    h("button", {
      type: "button",
      class: "lights",
      "aria-label": "Light or dark",
      press: turnLights
    })
  );
}

const nodes = new Map<string, HTMLElement>();
let pinned: string | undefined;

/** Things of the page that stand for several ids light up with any of them. */
function light(lit: Lit | undefined): void {
  document.body.toggleAttribute("data-picked", lit !== undefined);
  for (const node of document.querySelectorAll<HTMLElement>(".node")) {
    const ids = (node.dataset.ids ?? "").split("\n");
    node.toggleAttribute("data-lit", lit !== undefined && ids.some((id) => lit.has(id)));
  }
  lines.light(lit);
}

function pin(picked: Picked | undefined): void {
  pinned = picked?.id === pinned ? undefined : picked?.id;
  for (const [id, node] of nodes) node.setAttribute("aria-pressed", String(id === pinned));
  light(picked && pinned !== undefined ? litBy(data, picked) : undefined);
}

/** Makes `node` answer to a press, and to a pointer over it while nothing is pressed. */
const press: Press = (node, picked) => {
  nodes.set(picked.id, node);
  node.setAttribute("aria-pressed", "false");
  node.addEventListener("click", (event) => {
    event.stopPropagation();
    pin(picked);
  });
  node.addEventListener("pointerenter", ({ pointerType }) => {
    if (pointerType === "mouse" && pinned === undefined) light(litBy(data, picked));
  });
  node.addEventListener("pointerleave", () => {
    if (pinned === undefined) light(undefined);
  });
  return node;
};

function column(name: string, cards: HTMLElement[]): HTMLElement {
  return h("section", { class: "column", "aria-label": name }, ...cards);
}

const { causes, views, apps } = data;
const picture = h(
  "main",
  { class: causes.length > 0 ? "picture" : "picture no-cause" },
  causes.length > 0 &&
    column(
      "What changed",
      causes.map((cause) => causeCard(cause, press))
    ),
  column(
    "Fields",
    views.map((view) => viewCard(view, press))
  ),
  column(
    "Screens that read them",
    apps.map((app) => appCard(app, data, press))
  )
);
const lines = new Lines(picture, data, nodes);

document.body.append(top(), picture);
document.body.addEventListener("click", ({ target }) => {
  if (target instanceof Element && !target.closest(".top")) pin(undefined);
});
document.addEventListener("keydown", ({ key }) => {
  if (key === "Escape") pin(undefined);
});
new ResizeObserver(() => lines.draw()).observe(picture);
