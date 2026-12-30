/** Nothing is drawn by chance: a row follows from its column, its thing and its day alone. */

import { describe, expect, it, vi } from "vitest";
import { BUSY_MACHINE } from "../testing/own-app.js";
import {
  type OwnModel,
  type OwnWorld,
  ownWorld,
  type Row,
  setOf,
  sharedWorld,
  sums,
  texts
} from "./test-model.js";

vi.setConfig(BUSY_MACHINE);

const SHOP: OwnModel = {
  views: {
    items: {
      primary: { item: "item_number" },
      dimensions: {
        item_number: { type: "string", samples: ["CS-1001"] },
        ...texts("item_name", "supplier_name"),
        is_discontinued: "boolean"
      },
      measures: { unit_cost: "average" }
    },
    suppliers: {
      primary: { supplier: "supplier_id" },
      dimensions: texts("supplier_id", "supplier_name")
    },
    order_lines: {
      description: "One row per item on each purchase order.",
      foreign: { purchase_order: "po_number", item: "item_number", supplier: "supplier_id" },
      dimensions: { ...texts("po_number", "item_number", "supplier_id"), ordered_on: "date" },
      measures: sums("units_ordered")
    },
    price_list: {
      description: "One row per item.",
      foreign: { item: "item_number" },
      dimensions: { ...texts("item_number", "product_title"), is_discontinued: "boolean" },
      measures: { unit_cost: "average" }
    }
  }
};
const world = sharedWorld(SHOP);

/** Two questions of the data model and two of SQL, each of which wants a column of its own. */
const QUESTIONS: Array<(world: Pick<OwnWorld, "ask" | "read">) => Promise<Row[]>> = [
  (world) => world.ask("items", ["item_number", "item_name", "is_discontinued"], ["unit_cost"]),
  (world) => world.ask("order_lines", ["po_number", "supplier_id"], ["units_ordered"]),
  (world) => world.read("SELECT item_number, colour FROM shop.price_list ORDER BY 1"),
  (world) => world.read("SELECT ticket, opened_at FROM help.tickets WHERE state = 'waiting'")
];

describe("made-up rows", () => {
  it("are the same in the same order in every run, whatever was asked before", async () => {
    const answers = async (from: Pick<OwnWorld, "ask" | "read">, order: number[]) => {
      const all: Row[][] = [];
      for (const at of order) all[at] = await (QUESTIONS[at] as (typeof QUESTIONS)[0])(from);
      return all;
    };
    const first = await answers(world, [0, 1, 2, 3]);
    for (const rows of first) expect(rows.length).toBeGreaterThan(0);
    expect(await answers(world, [2, 0, 3, 1])).toEqual(first);
    const another = await ownWorld(SHOP);
    expect(await answers(another, [3, 2, 1, 0])).toEqual(first);
    await another.close();
  });

  it("say the same of an item in every table that names it, by a code like the one that is shown", async () => {
    const names = ["item_number", "item_name", "is_discontinued"];
    const items = await world.ask("items", names, ["unit_cost"]);
    const own = ["item_number", "product_title", "is_discontinued"];
    const prices = await world.ask("price_list", own, ["unit_cost"]);
    expect(prices.length).toBeGreaterThan(20);
    expect(prices.map(({ product_title: name, ...row }) => ({ ...row, item_name: name }))).toEqual(
      items
    );
    expect([...setOf(items, "item_number")].slice(0, 3)).toEqual(["CS-1001", "CS-1002", "CS-1003"]);
  });

  it("know no other clock than the one they are given", async () => {
    const [{ day, stamp } = {}] = await world.read(
      "SELECT CAST(current_date AS VARCHAR) AS day, CAST(now() AS VARCHAR) AS stamp"
    );
    expect(day).toBe("2026-12-25");
    expect(String(stamp)).toContain("2026-12-25 18:00:00");
    const summer = await ownWorld(SHOP, Date.UTC(2025, 5, 30, 9));
    const [{ last } = {}] = await summer.read(
      "SELECT CAST(max(ordered_on) AS VARCHAR) AS last FROM shop.order_lines"
    );
    await summer.close();
    expect(last).toBe("2025-06-30");
  });

  it("have a time of today where they have its date, also right after midnight", async () => {
    const dimensions = { store: "string", day: "date", last_order_at: "datetime" };
    const views = { days: { description: "One row per store per day.", dimensions } };
    const night = await ownWorld({ views }, Date.UTC(2026, 11, 28, 0, 30));
    const [{ n, off } = {}] = await night.read(`SELECT count(*) AS n,
      count(*) FILTER (WHERE last_order_at NOT BETWEEN day AND now()) AS off
      FROM shop.days WHERE day = today()`);
    await night.close();
    expect([Number(n) > 5, off]).toEqual([true, 0]);
  });
});
