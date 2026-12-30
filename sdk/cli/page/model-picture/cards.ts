/** The cards of the picture. What a file said is only ever text in them. */

import type { Picked } from "../../src/model-check/picture/lit.js";
import {
  type Cause,
  type FieldRow,
  type PictureApp,
  type PictureData,
  type PictureView,
  STATES,
  type State
} from "../../src/model-check/picture/shape.js";
import { h } from "../compare/dom.js";

export type Press = (node: HTMLElement, picked: Picked) => HTMLElement;

const MOST_NAMES = 4;

/** The ids that light a thing up. */
const on = (...ids: string[]) => ({ "data-ids": ids.join("\n") });

export function causeCard({ id, path, line, pieces }: Cause, press: Press): HTMLElement {
  const folder = path.slice(0, path.lastIndexOf("/") + 1);
  const said = pieces.map(({ where, was, now }) =>
    h(
      "span",
      { class: "piece" },
      h("b", {}, where),
      ...(was
        ? [h("code", { class: "was" }, "−"), h("code", { class: "was", title: was }, was)]
        : []),
      ...(now
        ? [h("code", { class: "now" }, "+"), h("code", { class: "now", title: now }, now)]
        : [])
    )
  );
  const name = h("strong", { title: folder }, path.slice(folder.length), h("span", {}, `:${line}`));
  const card = h("button", { type: "button", class: "card cause node", ...on(id) }, name, ...said);
  return press(card, { kind: "cause", id });
}

function fieldRow({ id, names, state, note }: FieldRow, press: Press): HTMLElement {
  const shown = names.length > MOST_NAMES + 1 ? names.slice(0, MOST_NAMES) : names;
  const rest = names.length - shown.length;
  const row = h(
    "button",
    { type: "button", class: `row field node ${state}`, title: names.join(", "), ...on(id) },
    ...shown.map((name) => h("code", {}, name)),
    rest > 0 && h("span", {}, `and ${rest} more`),
    note && h("small", {}, note)
  );
  return press(row, { kind: "row", id });
}

export function viewCard({ name, rows }: PictureView, press: Press): HTMLElement {
  return h(
    "section",
    { class: "card view" },
    h("h2", { class: "node", ...on(...rows.map(({ id }) => id)) }, name),
    ...rows.map((row) => fieldRow(row, press))
  );
}

/** The state of what a screen reads: of several, the one that hurts most. */
function stateOf(screen: string, { views }: PictureData): State | undefined {
  const states = views.flatMap(({ rows }) =>
    rows.filter(({ readers }) => readers.includes(screen)).map(({ state }) => state)
  );
  return STATES.find((state) => states.includes(state));
}

export function appCard(app: PictureApp, data: PictureData, press: Press): HTMLElement {
  const { id, name, untouched, screens } = app;
  const all = screens.map((screen) => screen.id);
  const title = h("button", { type: "button", class: "node", ...on(...all) }, name);
  const rows = screens.map((screen) => {
    const [place = "", ...others] = screen.places;
    const row = h(
      "button",
      {
        type: "button",
        class: `row screen node ${stateOf(screen.id, data) ?? ""}`,
        title: screen.places.join(", "),
        ...on(screen.id)
      },
      h("span", {}, screen.name),
      h("code", {}, others.length > 0 ? `${place} +${others.length}` : place)
    );
    return press(row, { kind: "screen", id: screen.id });
  });
  return h(
    "section",
    { class: "card app" },
    h(
      "h2",
      {},
      press(title, { kind: "app", id }),
      untouched &&
        h("span", { class: "tag moved node", ...on(...all) }, "not touched by this branch")
    ),
    ...rows
  );
}
