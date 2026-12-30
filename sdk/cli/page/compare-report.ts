/**
 * The report of `oxyc compare`: both versions' pictures with what differs
 * marked on them, and the list of it beside them. Everything it shows is in the
 * page itself; it asks nobody for anything.
 */

import type { Box, Entry, Line, ReportData, ReportView } from "../src/compare/shapes.js";
import { h } from "./compare/dom.js";

const data = JSON.parse(document.getElementById("found")?.textContent ?? "{}") as ReportData;

/** What the reader looks at now. */
let now: { screen: number; view: number; picked?: Entry } = { screen: 0, view: 0 };

const SIDES = ["Old", "New"] as const;

/** Some switches of which one is on. */
function switches(
  options: Array<readonly [label: string, detail: string]>,
  on: number,
  choose: (at: number) => void
): HTMLElement {
  return h(
    "nav",
    { class: "switches" },
    ...options.map(([label, detail], at) =>
      h(
        "button",
        { type: "button", "aria-pressed": at === on, press: () => choose(at) },
        label,
        detail !== "" && h("small", {}, detail)
      )
    )
  );
}

const isAt = (a: Entry["boxes"], b: Entry["boxes"] | undefined): boolean =>
  JSON.stringify(a) === JSON.stringify(b);

/**
 * How much further down the picked place is in the other version, in its pixels:
 * a picture starts so much lower that the place is beside itself.
 */
function shiftOf(boxes: Entry["boxes"] | undefined, side: 0 | 1): number {
  const [mine, other] = [boxes?.[side], boxes?.[1 - side]];
  return mine && other ? Math.max(0, other[1] - mine[1]) : 0;
}

/** One version's picture as wide as there is room, with a mark on all that differs. */
function whole({ pictures, marks }: ReportView, side: 0 | 1): HTMLElement {
  const picture = pictures[side];
  if (!picture) return h("p", { class: "none" }, "This version does not have this screen");
  const entries = data.screens[now.screen]?.lines.flatMap((line) => line.entries) ?? [];
  const percent = (part: number, all: number) => `${((part / all) * 100).toFixed(3)}%`;
  const { url, width: across, height: down } = picture;
  const place = ([left, top, width, height]: NonNullable<Box>): string =>
    `left:${percent(left, across)};top:${percent(top, down)};` +
    `width:${percent(width, across)};height:${percent(height, down)}`;
  const shift = shiftOf(now.picked?.boxes, side) / across;
  const style = `max-width:${across}px;margin-top:calc(min(100%, ${across}px) * ${shift})`;
  return h(
    "div",
    { class: "picture", style },
    // With its size, there is room for it before it is drawn, and a mark to go to.
    h("img", { src: url, width: across, height: down, alt: `${SIDES[side]} version` }),
    ...marks.map((boxes) => {
      const box = boxes[side];
      if (!box || box[1] > down) return null;
      const picked = isAt(boxes, now.picked?.boxes) ? " picked" : "";
      const props = { class: `mark${picked}`, style: place(box) };
      const entry = entries.find((one) => one.view === now.view && isAt(one.boxes, boxes));
      // What an earlier view shows, too, is in the list with that one.
      if (!entry) return h("div", props);
      const label = `${entry.where} ${entry.move}`;
      const press = () => show({ picked: entry });
      return h("button", { ...props, type: "button", "aria-label": label, press });
    })
  );
}

/** So much is shown above what was picked. */
const ABOVE = 60;

/** The picked place at its own size. In a version that does not have it, what is there instead. */
function closeUp({ pictures }: ReportView, { boxes }: Entry, side: 0 | 1): HTMLElement {
  const [picture, box] = [pictures[side], boxes[side] ?? boxes[1 - side]];
  if (!picture || !box) return h("div", {});
  const [left, top, width] = box;
  if (top > picture.height) return h("p", { class: "none" }, "Further down than the picture goes");
  const middle = left + width / 2;
  const style =
    `width:${picture.width}px;margin-top:-${Math.max(0, top - ABOVE)}px;` +
    `margin-left:clamp(min(0px, 100% - ${picture.width}px), 50% - ${middle}px, 0px)`;
  return h("div", {}, h("img", { src: picture.url, alt: "", style }));
}

function stage(views: ReportView[]): HTMLElement {
  const view = views[now.view] as ReportView;
  const { picked } = now;
  const side = (at: 0 | 1) => h("h3", {}, SIDES[at], h("span", {}, ` ${data.versions[at]}`));
  return h(
    "div",
    { class: "stage" },
    views.length > 1 &&
      switches(
        views.map(({ label, marks }) => [label, String(marks.length)]),
        now.view,
        (at) => show({ view: at, picked: undefined })
      ),
    h("div", { class: "pair" }, side(0), side(1)),
    picked && h("div", { class: "pair close" }, closeUp(view, picked, 0), closeUp(view, picked, 1)),
    h("div", { class: "pair whole" }, whole(view, 0), whole(view, 1))
  );
}

/** So many places of one thing are listed before the rest is folded. */
const SHOWN = 6;

function lineOf({ title, detail, entries }: Line): HTMLElement {
  const rows = entries.map((entry) =>
    h(
      "button",
      {
        type: "button",
        "aria-pressed": entry === now.picked,
        press: () => show({ view: entry.view, picked: entry })
      },
      entry.where,
      h("b", {}, entry.move)
    )
  );
  const [first, rest] = [rows.slice(0, SHOWN), rows.slice(SHOWN)];
  const isOpen = entries.indexOf(now.picked as Entry) >= SHOWN;
  return h(
    "section",
    {},
    h("h2", {}, title),
    detail !== "" && h("p", {}, detail),
    ...first,
    rest.length > 0 &&
      h("details", { open: isOpen }, h("summary", {}, `${rest.length} more`), ...rest)
  );
}

function list(): HTMLElement {
  const { lines = [], trouble = [] } = data.screens[now.screen] ?? {};
  return h(
    "aside",
    { class: "list" },
    ...trouble.map((text) => h("p", { class: "trouble" }, text)),
    ...lines.map(lineOf),
    ...data.same.map(([says, screens]) =>
      h("section", {}, h("h2", {}, says), ...screens.map((text) => h("p", {}, text)))
    ),
    data.notes.length > 0 &&
      h("section", {}, h("h2", {}, "Good to know"), ...data.notes.map((text) => h("p", {}, text)))
  );
}

/** Draw the page again with some of what it shows changed. */
function show(change: Partial<typeof now>): void {
  now = { ...now, ...change };
  const screen = data.screens[now.screen];
  const scrolled = document.querySelector(".list")?.scrollTop ?? 0;
  const said = list();
  // A screen may have nothing to show beside each other, and stop at an error all the same.
  const shown = screen?.views.length
    ? stage(screen.views)
    : h("p", { class: "none" }, "No number moved");
  document.body.replaceChildren(
    h(
      "header",
      {},
      h("h1", {}, data.app),
      h("p", {}, `${data.versions.join(" → ")}. Both show the same made-up data.`),
      ...data.above.map((text) => h("p", { class: "trouble" }, text))
    ),
    screen
      ? switches(
          data.screens.map(({ label, detail }) => [label, detail]),
          now.screen,
          openScreen
        )
      : "",
    h("main", {}, shown, said)
  );
  said.scrollTop = change.screen === undefined ? scrolled : 0;
  said.querySelector<HTMLElement>("[aria-pressed=true]")?.focus({ preventScroll: true });
  document.querySelector(".mark.picked")?.scrollIntoView({ block: "center" });
}

/** Every screen opens at the first thing there is to say of it. */
function openScreen(at: number): void {
  const picked = data.screens[at]?.lines[0]?.entries[0];
  show({ screen: at, view: picked?.view ?? 0, picked });
  // On a phone the page itself is moved to what is picked, too.
  window.scrollTo(0, 0);
}

openScreen(0);
