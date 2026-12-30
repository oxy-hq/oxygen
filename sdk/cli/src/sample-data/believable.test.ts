/** What the rows hold: the words a page filters by, sizes one can believe, and something that is wrong. */

import { describe, expect, it, vi } from "vitest";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { unitOf } from "./measures.js";
import { grouped, numbers, type Row, setOf, sharedWorld, sums, texts } from "./test-model.js";

vi.setConfig(BUSY_MACHINE);

describe("a number is a number of what its name or its description says", () => {
  it.each([
    ["net_sales", "", "money"],
    ["units_30d", "", "units"],
    ["latest_cost", "", "price"],
    ["shelf_pack_qty", "", "pack"],
    ["supplier_count", "", "few"],
    ["goods_cost_up", "", "few"],
    ["order_count", "", "count"],
    ["linked_order_count", "Linked orders behind lead_time_median.", "sample"],
    ["impressions", "", "views"],
    // A percentage nothing more is said of is kept as a fraction.
    ["margin_pct", "", "share"],
    ["margin_pct", "0 to 100.", "percent"],
    ["margin", "What is left, as a fraction (0.2 = 20%).", "share"],
    ["sell_rate", "The item's units per day over the last weeks.", "units"],
    ["age_days", "", "days"],
    ["score", "Out of 5 stars.", "rating"],
    ["score", "", "score"]
  ])("%s %j: %s", (name, says, unit) => {
    expect(unitOf({ name, says })).toBe(unit);
  });
});

/** What tells that an item is out, from what is seldom to what is less so. */
const OUT = { dark: "boolean", in_danger: "boolean", web_out: "boolean" } as const;

const world = sharedWorld({
  views: {
    stores: {
      primary: { store: "store_id" },
      dimensions: {
        ...texts("store_id", "store_name", "city"),
        latitude: "number",
        longitude: "number"
      }
    },
    items: {
      primary: { item: "item_number" },
      dimensions: {
        ...texts("item_number", "item_name"),
        shelf: { type: "string", samples: ["Bakery", "Dairy", "Produce"] },
        risk: { type: "string", description: "How soon it runs out: `soon`, `watch` or `fine`." },
        orders: { type: "string", description: "Every quantity ordered, comma-separated." },
        out_7: { type: "number", description: "Days out of stock in the last 7." },
        out_30: { type: "number", description: "Days out of stock in the last 30." }
      },
      measures: { ...sums("on_hand", "units_30d"), margin_pct: "average" }
    },
    shelf_days: {
      description: "One row per item per day.",
      foreign: { item: "item_number" },
      dimensions: { item_number: "string", day: "date", ...OUT },
      measures: sums("shelf_stock")
    },
    store_days: {
      description: "One row per store per day.",
      foreign: { store: "store_id" },
      dimensions: { store_id: "string", day: "date", is_complete: "boolean" },
      measures: sums("net_sales", "labor_cost", "labor_hours")
    },
    rollout_days: {
      description: "One row per day.",
      dimensions: { day: "date", era: { type: "string", samples: ["by hand", "trial", "live"] } }
    },
    punches: {
      description: "Clock entries (one row per stamp).",
      foreign: { store: "store_id" },
      dimensions: { store_id: "string", hours: "number" }
    },
    price_list: {
      description: "One row per supplier item and unit: CS or EA.",
      dimensions: {
        supplier: "string",
        upc: { type: "string", description: "The supplier's item number." },
        unit: { type: "string", samples: ["CS", "EA"] }
      }
    },
    checks: {
      primary: { check: "check_id" },
      dimensions: { check_id: "string", passed: "boolean", is_overdue: "boolean", score: "number" }
    },
    offers: {
      primary: { offer: "offer_id" },
      dimensions: {
        offer_id: "string",
        state: { type: "string", description: "active, paused or retired, today." },
        currency: "string",
        start_date: "date",
        end_date: "date",
        rules: { type: "string", description: "What decides who sees it, as JSON text." },
        groups: { type: "string", description: "Who sees it, as shop JSON: [{group, share}]." }
      },
      measures: { cost_eur: { type: "sum", description: "What the offers cost, in EUR." } }
    }
  }
});

/** The part of `rows` for which `test` holds. */
const share = (rows: Row[], test: (row: Row) => boolean): number =>
  rows.filter(test).length / rows.length;

/** That each of some numbers is between two others. */
function areWithin(all: number[], low: number, high: number): void {
  expect(all.length).toBeGreaterThan(0);
  expect(all.filter((one) => !(one >= low && one <= high))).toEqual([]);
}

describe("the rows of a made-up shop", () => {
  it("hold the words the data model shows, and those its descriptions list", async () => {
    const items = await world.ask("items", ["item_number", "shelf", "risk"]);
    expect(setOf(items, "shelf")).toEqual(new Set(["Bakery", "Dairy", "Produce"]));
    expect(setOf(items, "risk")).toEqual(new Set(["soon", "watch", "fine"]));
  });

  it("list the quantities that were ordered, by the case and the smallest first", async () => {
    const items = await world.ask("items", ["item_number", "orders"]);
    const lists = items.map(({ orders }) => String(orders).split(",").map(Number));
    expect(new Set(lists.map(String)).size).toBeGreaterThan(items.length / 2);
    for (const list of lists) {
      expect([list, list.length > 2, list.every((one) => one > 0 && one % 12 === 0)]).toEqual([
        [...list].sort((a, b) => a - b),
        true,
        true
      ]);
    }
  });

  it("are as many as the model says, also where no column is called like what they are", async () => {
    const punches = await world.ask("punches", ["store_id", "hours"]);
    expect(punches.length).toBeGreaterThan(2 * setOf(punches, "store_id").size);
    const prices = await world.ask("price_list", ["upc", "unit"]);
    expect(prices.length).toBe(2 * setOf(prices, "upc").size);
  });

  it("leave empty what only the app can read, in the form it reads", async () => {
    const offers = await world.ask("offers", ["offer_id", "rules", "groups"]);
    expect(setOf(offers, "rules")).toEqual(new Set(["{}"]));
    expect(setOf(offers, "groups")).toEqual(new Set(["[]"]));
  });

  it("show some items that have run out, of late or before, and some that hardly sell", async () => {
    const names = ["item_number", "out_7", "out_30"];
    const items = await world.ask("items", names, ["on_hand", "units_30d", "margin_pct"]);
    areWithin([share(items, (row) => Number(row.on_hand) === 0)], 0.001, 0.25);
    areWithin([share(items, (row) => Number(row.out_7) > 1)], 0.05, 0.4);
    // The days of the last week are among those of the last month.
    expect(items.filter((row) => Number(row.out_7) > Number(row.out_30))).toEqual([]);
    areWithin(numbers(items, "out_30"), 0, 30);
    const sold = numbers(items, "units_30d").sort((a, b) => a - b);
    expect(sold.at(-1)).toBeGreaterThan(8 * (sold[Math.floor(sold.length / 10)] as number));
    areWithin(numbers(items, "margin_pct"), 0.01, 0.99);
  });

  it("show stock that runs out now and then, and is filled again", async () => {
    const days = await world.ask("shelf_days", ["item_number", "day"], ["shelf_stock"], {
      limit: 10_000,
      filters: [{ field: "shelf_days.day", op: "gte", value: "2026-08-01" }]
    });
    const items = [...grouped(days, "item_number").values()].map((rows) => {
      const inTurn = rows.sort((a, b) => (String(a.day) < String(b.day) ? -1 : 1));
      return numbers(inTurn, "shelf_stock");
    });
    const filled = items.filter((left) => left.some((one, at) => one > 0 && left[at - 1] === 0));
    expect(filled.length).toBeGreaterThan(0);
    for (const left of items) expect(left.filter((one) => one === 0).length).toBeLessThan(60);
  });

  it("have each store in a town that is not called like a store, all in one state", async () => {
    const stores = await world.ask("stores", ["store_name", "city", "latitude", "longitude"]);
    const names = setOf(stores, "store_name");
    expect(names.size).toBe(stores.length);
    expect(stores.filter(({ city }) => names.has(city))).toEqual([]);
    expect(setOf(stores, "city").size).toBeGreaterThan(5);
    areWithin(numbers(stores, "latitude"), 33, 38);
    areWithin(numbers(stores, "longitude"), -122, -117);
  });

  it("pay a fair wage in every store, and about a quarter of the sales in most", async () => {
    const amounts = ["net_sales", "labor_cost", "labor_hours"];
    const stores = await world.ask("store_days", ["store_id"], amounts);
    const ratio = (one: string, other: string) =>
      stores.map((row) => Number(row[one]) / Number(row[other]));
    areWithin(ratio("labor_cost", "labor_hours"), 16, 22);
    const usual = ratio("labor_cost", "net_sales").filter((one) => one > 0.18 && one < 0.34);
    expect(usual.length).toBeGreaterThan(stores.length / 2);
  });

  it("call only the day incomplete that is not over, and go from one era to the next", async () => {
    const open = await world.ask("store_days", ["day"], [], {
      filters: [{ field: "store_days.is_complete", op: "eq", value: false }]
    });
    expect([...setOf(open, "day")]).toEqual(["2026-12-25"]);
    const days = await world.ask("rollout_days", ["day", "era"], [], {
      orders: [{ field: "rollout_days.day" }]
    });
    const turns = days.map(({ era }) => era).filter((era, at, all) => era !== all[at - 1]);
    expect(turns).toEqual(["by hand", "trial", "live"]);
  });

  it("say of most checks that they passed and scored well, and of a few that not", async () => {
    const checks = await world.ask("checks", ["check_id", "passed", "is_overdue", "score"]);
    areWithin([share(checks, ({ passed }) => passed === true)], 0.8, 0.99);
    areWithin([share(checks, ({ is_overdue: is }) => is === true)], 0.01, 0.2);
    areWithin(numbers(checks, "score"), 5, 100);
    areWithin([share(checks, ({ score }) => Number(score) > 80)], 0.5, 0.99);
  });

  it("are in danger of running out only where something is out, and dark only in that danger", async () => {
    const days = await world.ask("shelf_days", ["item_number", "day", ...Object.keys(OUT)]);
    expect(days.filter((row) => row.dark && !row.in_danger)).toEqual([]);
    expect(days.filter((row) => row.in_danger && !row.web_out)).toEqual([]);
    const shares = Object.keys(OUT).map((flag) => share(days, (row) => row[flag] === true));
    expect(shares).toEqual([...new Set(shares)].sort((a, b) => a - b));
    areWithin(shares, 0.005, 0.12);
  });

  it("have offers that end after they start, in the money the shop counts in", async () => {
    const names = ["offer_id", "state", "currency", "start_date", "end_date"];
    const offers = await world.ask("offers", names);
    expect(offers.filter((row) => String(row.start_date) >= String(row.end_date))).toEqual([]);
    expect(setOf(offers, "currency")).toEqual(new Set(["EUR"]));
    // Most are in use: `paused` and `retired` are seldom.
    areWithin([share(offers, ({ state }) => state === "active")], 0.7, 0.99);
  });
});
