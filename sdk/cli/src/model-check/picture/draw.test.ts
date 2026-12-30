import { describe, expect, it } from "vitest";
import { type Changes, checkOf, instead } from "../made-up.js";
import { pictureOf } from "./draw.js";
import { litBy } from "./lit.js";
import type { PictureData } from "./shape.js";

const APP = "apps/order-plan/page/main.js";
const STOCK = "semantics/views/stock_on_hand.view.yml";
const SALES = "semantics/views/item_sales.view.yml";
const ITEMS = "semantics/views/items.view.yml";
const SCREEN = "apps/order-plan main.js";

const renamed = { [STOCK]: instead("- name: units_on_hand", "- name: on_hand") };
const less = { [SALES]: instead("expr: units\n", "expr: units - returned\n") };

const draw = async (change: Changes, live?: Changes) => pictureOf(await checkOf(change, live));

/** View, state, fields and readers of every row. */
const rowsOf = ({ views }: PictureData): unknown[] =>
  views.flatMap(({ name, rows }) =>
    rows.map(({ state, names, readers }) => [name, state, names, readers])
  );

describe("the picture of a check", () => {
  it("joins what changed with its fields, and these with the screens that read them", async () => {
    const picture = await draw(less);
    expect(picture).toMatchObject({
      title: "1 app reads a number you changed, and this branch does not touch it",
      facts: "against origin/main · 1 app, 4 questions",
      views: [{ rows: [{ causes: picture.causes.map(({ id }) => id) }] }],
      apps: [{ name: "Order plan", untouched: true }]
    });
    const pieces = [{ where: "units_sold", was: "units", now: "units - returned" }];
    expect(picture.causes).toMatchObject([{ path: SALES, line: 22, pieces }]);
    expect(rowsOf(picture)).toEqual([["item_sales", "moved", ["units_sold"], [SCREEN]]]);
    const screens = [{ id: SCREEN, name: "main.js", places: ["page/main.js:39"] }];
    expect(picture.apps[0]?.screens).toEqual(screens);
  });

  it("says what is wrong with a field that fails, and what may be meant", async () => {
    const picture = await draw(renamed);
    expect(picture.title).toBe("Order plan will fail");
    expect(rowsOf(picture)).toEqual([["stock_on_hand", "fails", ["units_on_hand"], [SCREEN]]]);
    expect(picture.views[0]?.rows[0]?.note).toBe(
      "no such field in stock_on_hand, did you mean stock_on_hand.on_hand?"
    );
  });

  it("shows what only this branch has, for the app that waits for it", async () => {
    const more =
      "  - name: on_hand\n    type: sum\n    expr: units_on_hand\n  - name: units_on_hand";
    const asks = { [APP]: instead("units_on_hand", "on_hand") };
    const picture = await draw({ [STOCK]: instead("  - name: units_on_hand", more), ...asks });
    expect(picture.title).toBe("Ship the data model before the app");
    expect(rowsOf(picture)).toEqual([["stock_on_hand", "new", ["on_hand"], [SCREEN]]]);
    // Without the old name, the build that is live has nothing to ask for.
    const both = await draw({ ...renamed, ...asks });
    expect(both.title).toBe("Order plan will fail until its new build is live");
    expect(rowsOf(both)).toEqual([
      ["stock_on_hand", "fails", ["units_on_hand"], [SCREEN]],
      ["stock_on_hand", "new", ["on_hand"], [SCREEN]]
    ]);
  });

  it("draws a data model that is refused as a whole, though nobody asks for the file", async () => {
    const odd = instead("units_on_hand\n    type: sum", "units_on_hand\n    type: boolean");
    const refused = await draw({ [STOCK]: odd });
    expect(refused.title).toBe("The platform will refuse this data model");
    expect(rowsOf(refused)).toEqual([["stock_on_hand", "fails", ["the whole view"], [SCREEN]]]);
    const torn = await draw({ "semantics/views/torn.view.yml": "name: [" });
    expect(rowsOf(torn)).toEqual([["torn", "fails", ["the whole view"], []]]);
  });

  it("is empty when nothing is wrong, or when it is so in the live version already", async () => {
    for (const picture of [await draw({}, renamed), await draw({})]) {
      expect(picture).toMatchObject({
        title: "This branch breaks no question of an app",
        views: [],
        apps: []
      });
    }
  });

  it("puts what fails first, then the apps that this branch does not touch", async () => {
    const check = await checkOf({ ...less, ...renamed });
    const [change] = check.changed;
    const [place] = change?.at ?? [];
    if (!change || !place) throw new Error("no change");
    const readBy = (dir: string) => ({ ...place, app: { name: dir, slug: dir, dir } });
    const apps = check.apps.flatMap((app) => [
      { ...app, untouched: false },
      { ...app, dir: "mine", untouched: false },
      { ...app, dir: "other" }
    ]);
    const changed = [{ ...change, at: [readBy("mine"), readBy("other")] }];
    const picture = pictureOf({ ...check, apps, changed });
    expect(picture.apps.map(({ id }) => id)).toEqual(["apps/order-plan", "other", "mine"]);
    expect(pictureOf({ ...check, apps, changed, willFail: [] }).title).toBe(
      "2 apps read a number you changed, and this branch does not touch 1 of them"
    );
  });
});

describe("a press in the picture", () => {
  it("lights the whole path of a thing, and nothing beside it", async () => {
    const check = await checkOf({ ...less, [ITEMS]: instead("type: average", "type: max") });
    const [cost, sold] = check.changed;
    if (!cost || !sold) throw new Error("no change");
    const app = { name: "Bids", slug: "bids", dir: "apps/bids" };
    const bids = cost.at.map((where) => ({ ...where, app, path: "apps/bids/bids.js" }));
    const changed = [{ ...cost, at: [...cost.at, ...bids] }, sold];
    const picture = pictureOf({ ...check, changed });
    const lit = (kind: Parameters<typeof litBy>[1]["kind"], id: string): string[] =>
      [...litBy(picture, { kind, id })].sort();
    const BIDS = "apps/bids bids.js";
    const ofCost = ["cause 1", "items 1"];
    const ofSold = ["cause 2", "item_sales 1"];
    expect(lit("cause", "cause 1")).toEqual([BIDS, SCREEN, ...ofCost]);
    expect(lit("row", "item_sales 1")).toEqual([SCREEN, ...ofSold]);
    expect(lit("screen", BIDS)).toEqual([BIDS, ...ofCost]);
    expect(lit("app", "apps/order-plan")).toEqual([SCREEN, ...ofCost, ...ofSold].sort());
  });
});
