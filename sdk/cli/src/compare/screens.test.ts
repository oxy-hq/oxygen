import { describe, expect, it } from "vitest";
import { type Screen, screenList } from "./screens.js";
import type { Link } from "./shapes.js";

const BASE = "/customer-apps/corner-shop/order-plan/";
const link = (path: string, label = path, nav = true): Link => ({ path: BASE + path, label, nav });
const inText = (path: string): Link => link(path, "See more", false);

/** Every screen that is opened when the first one links to all of these. */
function opened(before: Link[], after = before) {
  const list = screenList(BASE, "Order Plan");
  const screens: Screen[] = [];
  for (let screen = list.next(); screen; screen = list.next()) {
    if (screens.length === 0) list.add([before, after]);
    screens.push(screen);
  }
  return { list, screens, paths: screens.map(({ path }) => path) };
}

describe("which screens are opened", () => {
  it("opens what the app gets about by, under the names it gives them", () => {
    const { list, paths } = opened([link("", "Plan"), inText("notes"), link("notes", "Notes")]);
    expect(paths.map(list.labelOf)).toEqual(["Plan", "Notes"]);
  });

  it("opens two of many items and says how many it left out", () => {
    const { list, paths } = opened([1, 2, 3, 4, 5].map((n) => inText(`items/CS-100${n}`)));
    expect(paths).toEqual(["", "items/CS-1001", "items/CS-1002"]);
    expect(list.leftOut()).toEqual([{ like: "items/…", count: 3 }]);
  });

  it("opens every tile of a home screen, and thirty screens at the most", () => {
    const tiles = ["orders", "stock", "notes", "prices"].map((at) => inText(`#/${at}`));
    expect(opened(tiles).paths).toEqual(["", "#/orders", "#/stock", "#/notes", "#/prices"]);
    const many = opened(Array.from({ length: 90 }, (_, at) => link(`list-${at}`)));
    expect(many.paths).toHaveLength(30);
    expect(many.list.leftOut()).toEqual([{ like: "…", count: 61 }]);
  });

  it("opens no file, no function and no other app", () => {
    const kiosk = { ...link("kiosk"), path: "/customer-apps/corner-shop/kiosk-in-the-shop/orders" };
    expect(opened([link("prices.pdf"), link("fn/save"), kiosk, link("#/notes")]).paths).toEqual([
      "",
      "#/notes"
    ]);
  });

  it("knows a screen that only one version has, and opens it last", () => {
    const { screens } = opened(
      [link("prices"), link("notes"), inText("stock")],
      [link("suppliers"), link("notes"), inText("waste")]
    );
    expect(screens.slice(1)).toEqual([
      { path: "notes", isIn: [true, true] },
      { path: "prices", isIn: [true, false] },
      { path: "suppliers", isIn: [false, true] },
      { path: "stock", isIn: [true, false] },
      { path: "waste", isIn: [false, true] }
    ]);
  });

  it("opens an item in both versions, though only one of them lists it", () => {
    const { screens } = opened([inText("items/CS-1001")], [inText("items/CS-1002")]);
    expect(screens.slice(1)).toEqual([
      { path: "items/CS-1001", isIn: [true, true] },
      { path: "items/CS-1002", isIn: [true, true] }
    ]);
  });
});
