/** Tables of different size tell of the same amounts: that is what a page and a person add up. */

import { describe, expect, it, vi } from "vitest";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { type Row, setOf, sharedWorld, sums, texts, total } from "./test-model.js";

vi.setConfig(BUSY_MACHINE);

const world = sharedWorld({
  views: {
    stores: { primary: { store: "store_id" }, dimensions: texts("store_id", "store_name") },
    items: {
      primary: { item: "item_number" },
      dimensions: texts("item_number", "item_name"),
      measures: {
        unit_price: "average",
        ...sums("units_30d", "units_prior_30d", "units_7d", "net_sales_30d")
      }
    },
    item_days: {
      description: "One row per item, store and day.",
      foreign: { item: "item_number", store: "store_id" },
      dimensions: { ...texts("item_number", "store_id"), day: "date" },
      measures: sums("net_sales", "units")
    },
    item_periods: {
      description: "One row per item and period.",
      foreign: { item: "item_number" },
      dimensions: {
        item_number: "string",
        period: { type: "string", samples: ["last_30", "prior_30"] }
      },
      measures: sums("units")
    },
    store_days: {
      description: "One row per store per day.",
      foreign: { store: "store_id" },
      dimensions: { ...texts("store_id", "month"), day: "date" },
      measures: sums("net_sales", "units")
    },
    store_months: {
      description: "One row per store per month.",
      foreign: { store: "store_id" },
      dimensions: { store_id: "string", month: { type: "string", samples: ["2026-11"] } },
      measures: sums("net_sales", "units")
    },
    company_days: {
      description: "One row per day.",
      dimensions: { day: "date" },
      measures: sums("net_sales", "units")
    },
    campaign_days: {
      description: "One row per campaign and store per day: what its ads sold.",
      foreign: { campaign: "campaign_id", store: "store_id" },
      dimensions: { ...texts("campaign_id", "store_id"), day: "date" },
      measures: sums("sales")
    },
    channel_days: {
      description: "One row per store and channel per day.",
      foreign: { store: "store_id" },
      dimensions: {
        store_id: "string",
        channel: { type: "string", samples: ["shop", "web"] },
        day: "date"
      },
      measures: sums("sales")
    },
    stock: {
      description: "One row per item per store per day.",
      foreign: { item: "item_number", store: "store_id" },
      dimensions: { ...texts("item_number", "store_id"), snapshot_date: "date" },
      measures: sums("on_hand", "sold_qty")
    },
    stock_now: {
      description: "One row per item: what lies in all stores today.",
      foreign: { item: "item_number" },
      dimensions: { item_number: "string" },
      measures: sums("on_hand")
    }
  },
  // The app's own table, which keeps three kinds of rows side by side.
  manifest: { airhouseMigrations: { dir: "warehouse" } },
  files: {
    "warehouse/0001.sql": `CREATE TABLE IF NOT EXISTS shop_app.summary (
      kind VARCHAR, -- daily | weekly | by_channel
      month VARCHAR, date VARCHAR, week VARCHAR, channel VARCHAR, clicks BIGINT
    );`,
    "src/summary.ts": `export const SUMMARY =
      "SELECT kind, month, date, week, channel, clicks, first_day, last_day FROM shop_app.summary";`
  }
});

/** What each `key` has of `value`, by its text: a day and a day with a time are one. */
const byKey = (rows: Row[], key: string, value: string): Map<string, number> =>
  new Map(
    rows.map((row) => [String(row[key]).slice(0, 10), Number(Number(row[value]).toFixed(2))])
  );

/** From one day of 2026 to another, as a question writes it. */
const between = (field: string, from: string, to: string) => ({
  filters: [{ field, op: "in_date_range", from: `2026-${from}`, to: `2026-${to}` }]
});

describe("amounts that several tables tell of", () => {
  it.each(["net_sales", "units"])(
    "a store has the %s of its items, a day of all stores",
    async (of) => {
      const stores = byKey(await world.ask("store_days", ["store_id"], [of]), "store_id", of);
      expect(stores.size).toBeGreaterThan(5);
      const items = await world.ask("item_days", ["store_id"], [of]);
      expect(byKey(items, "store_id", of)).toEqual(stores);
      const company = byKey(await world.ask("company_days", ["day"], [of]), "day", of);
      expect(company.size).toBeGreaterThan(700);
      expect(byKey(await world.ask("store_days", ["day"], [of]), "day", of)).toEqual(company);
    }
  );

  it("a month is the sum of its days, and the last one ends today", async () => {
    const months = byKey(await world.ask("store_months", ["month"], ["units"]), "month", "units");
    expect(months.size).toBeGreaterThan(23);
    const days = await world.ask("store_days", ["month"], ["units"]);
    expect(byKey(days, "month", "units")).toEqual(months);
  });

  it("the last thirty days, the thirty before and the last seven are days of the item", async () => {
    const said = await world.ask(
      "items",
      ["item_number"],
      ["units_30d", "units_prior_30d", "units_7d"]
    );
    for (const [name, from, to] of [
      ["units_30d", "11-26", "12-25"],
      ["units_prior_30d", "10-27", "11-25"],
      ["units_7d", "12-19", "12-25"]
    ] as const) {
      const days = between("item_days.day", from, to);
      const sold = byKey(
        await world.ask("item_days", ["item_number"], ["units"], days),
        "item_number",
        "units"
      );
      for (const [item, units] of byKey(said, "item_number", name)) {
        expect([name, item, units]).toEqual([name, item, sold.get(item) ?? 0]);
      }
    }
    const periods = await world.ask("item_periods", ["item_number", "period"], ["units"]);
    expect(periods).toHaveLength(2 * said.length);
    const last = periods.filter(({ period }) => period === "last_30");
    expect(total(last, "units")).toBe(total(said, "units_30d"));
  });

  it("whole units stay whole, money has cents, and a price is no part of a sum", async () => {
    const rows = await world.ask("item_days", ["store_id", "day"], ["units", "net_sales"]);
    expect(rows.filter(({ units }) => !Number.isInteger(Number(units)))).toEqual([]);
    expect(rows.some(({ net_sales }) => !Number.isInteger(net_sales))).toBe(true);
    const items = await world.ask("items", ["item_number"], ["unit_price"]);
    const prices = items.map((row) => Number(row.unit_price));
    expect([Math.min(...prices) > 0.5, Math.max(...prices) < 100]).toEqual([true, true]);
  });

  it("stock adds up over the stores, never over the days, and lasts for some weeks", async () => {
    const on = async (day: string, by: string[]) =>
      world.ask("stock", by, ["on_hand", "sold_qty"], between("stock.snapshot_date", day, day));
    const now = byKey(
      await world.ask("stock_now", ["item_number"], ["on_hand"]),
      "item_number",
      "on_hand"
    );
    expect(now.size).toBeGreaterThan(20);
    const today = await on("12-25", ["item_number"]);
    expect(byKey(today, "item_number", "on_hand")).toEqual(now);
    const [there, sold] = [total(today, "on_hand"), total(today, "sold_qty")];
    expect(there).toBeGreaterThan(5 * sold);
    const before = total(await on("12-24", ["item_number"]), "on_hand");
    expect(Math.abs(there - before)).toBeLessThan(there / 5);
  });

  it("one word in common proves nothing: what ads sold is not what the shops sold", async () => {
    const [ads, shops] = [
      total(await world.ask("campaign_days", [], ["sales"]), "sales"),
      total(await world.ask("channel_days", [], ["sales"]), "sales")
    ];
    expect(ads).toBeGreaterThan(0);
    expect(ads).not.toBe(shops);
  });
});

it("a table with several kinds of rows has each as often as its name says", async () => {
  const rows = await world.read(`SELECT kind, date, week, channel, clicks, first_day, last_day
    FROM shop_app.summary WHERE month IN ('2026-10', '2026-12')`);
  const of = (kind: string): Row[] => rows.filter((row) => row.kind === kind);
  // Of this month only the days so far count.
  expect(setOf(of("daily"), "date").size).toBe(31 + 25);
  expect(setOf(of("weekly"), "week").size).toBe(4 + 3);
  const months = of("by_channel").map((row) => [row.first_day, row.last_day].join(" to "));
  expect(new Set(months)).toEqual(
    new Set(["2026-10-01 to 2026-10-31", "2026-12-01 to 2026-12-25"])
  );
  expect(total(of("by_channel"), "clicks")).toBeGreaterThan(0);
  expect(total(of("by_channel"), "clicks")).toBe(total(of("daily"), "clicks"));
});
