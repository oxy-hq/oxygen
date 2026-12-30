/** The amounts of one row fit each other: what follows from what, and what adds up to what. */

import { describe, expect, it, vi } from "vitest";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { isSum, planOf } from "./follows.js";
import { type Row, sharedWorld, sums, texts, total } from "./test-model.js";

vi.setConfig(BUSY_MACHINE);

/** The plan of amounts that stand together in tables. */
const planFor = (...tables: string[][]) =>
  planOf(new Set(tables.flat()), {
    ofRecords: false,
    alike: () => true,
    tables: tables.map((names) => new Set(names))
  });

/** What an amount is made from: `from` one other, or some that are added and taken off. */
function madeFrom(name: string, ...tables: string[][]): string {
  const made = planFor(...tables).get(name);
  if (!made) return "nothing";
  if (!isSum(made)) return made.from;
  return [made.plus.join(" + "), ...made.minus].join(" - ");
}

const WEB = ["fax_units", "shop_units", "total_units", "web_shop_units", "web_total_units"];

describe("what an amount is made from", () => {
  it.each([
    ["clicks", "impressions", ["impressions", "clicks"]],
    ["purchases", "clicks", ["impressions", "clicks", "purchases"]],
    // Not all who click come to the site, and not all who come to its till buy.
    ["sessions", "link_clicks", ["clicks", "link_clicks", "sessions"]],
    ["purchases", "checkouts", ["clicks", "sessions", "checkouts", "purchases"]],
    ["broad_cost", "total_cost", ["clicks", "broad_cost", "total_cost"]],
    ["web_spend", "spend", ["revenue", "spend", "web_spend"]],
    ["sales_online", "sales", ["sales", "sales_online"]],
    ["cancelled_units", "units", ["orders", "units", "cancelled_units"]],
    ["budget_sales", "net_sales", ["net_sales", "budget_sales"]],
    ["available_qty", "on_hand_qty", ["on_hand_qty", "available_qty"]],
    ["came_partial_count", "came_po_count", ["po_count", "came_partial_count", "came_po_count"]],
    // It is not this month's.
    ["prior_net_sales", "nothing", ["net_sales", "prior_net_sales"]],
    ["warehouse_on_hand", "nothing", ["store_on_hand", "warehouse_on_hand"]],
    // Overtime is a part of all hours, and the usual ones are what is left.
    ["overtime_hours", "total_hours", ["total_hours", "overtime_hours"]],
    ["total_spend", "print_spend + radio_spend", ["print_spend", "radio_spend", "total_spend"]],
    ["total_amount", "amount + tax_amount", ["amount", "tax_amount", "total_amount"]],
    ["net_sales", "gross_sales - discounts", ["gross_sales", "discounts", "net_sales"]],
    // Of two totals in a table each has parts of its own, or shares those that have no other name.
    ["total_units", "fax_units + shop_units", WEB],
    ["web_total_units", "fax_units + web_shop_units", WEB]
  ])("%s: %s", (name, from, beside) => {
    expect(madeFrom(name, beside)).toBe(from);
  });

  it("is what stands beside it in a table, not what another table has", () => {
    const tills = ["total_fees", "cash_fees", "card_fees"];
    expect(madeFrom("total_fees", tills, ["web_fees", "fees_paid"])).toBe("card_fees + cash_fees");
  });

  it("is never itself, however the amounts lead to each other", () => {
    const names = ["gross_sales", "net_sales", "sales", "orders", "units", "discounts", "hours"];
    const plan = planFor(names);
    const leadsTo = (name: string, seen: string[] = []): string[] => {
      const made = plan.get(name);
      const from = !made ? [] : isSum(made) ? [...made.plus, ...made.minus] : [made.from];
      return from.flatMap((one) =>
        seen.includes(one) ? [one] : [one, ...leadsTo(one, [...seen, one])]
      );
    };
    for (const name of names) expect(leadsTo(name)).not.toContain(name);
  });
});

const STORE_DAY = {
  description: "One row per store per day.",
  foreign: { store: "store_id" },
  dimensions: { store_id: "string", day: "date" }
};

const said = (description: string) => ({ type: "number", description });

const world = sharedWorld({
  views: {
    ad_list: {
      description: "One row per ad.",
      primary: { ad: "ad_id" },
      dimensions: { ad_id: "string" },
      measures: sums("impressions", "clicks", "total_cost", "purchases", "sales")
    },
    store_days: {
      ...STORE_DAY,
      measures: sums(
        ...["gross_sales", "discounts", "net_sales", "check_count", "guest_count"],
        ...["total_hours", "overtime_hours", "regular_hours"],
        ...["print_spend", "radio_spend", "total_spend"]
      )
    },
    hub_stock: {
      description: "One row per item.",
      primary: { item: "item_id" },
      dimensions: {
        item_id: "string",
        hub_all_units: said("All it holds or expects: `hub_there_units` + `hub_coming_units`."),
        hub_there_units: said("What lies there: available + shelf transfer + held."),
        hub_coming_units: said("Not there yet; working + shipped summed, which is two."),
        hub_inbound_working_units: "number",
        hub_inbound_shipped_units: "number",
        hub_available_units: "number",
        hub_shelf_transfer_units: "number",
        hub_held_units: said("Units that cannot be sold."),
        hub_held_order_units: said("The part of held that is promised to an order."),
        hub_held_move_units: said("The part of held that waits for a move."),
        shop_held_units: "number",
        depot_sellable_quantity: "number",
        depot_inbound_quantity: "number",
        depot_total_quantity: "number",
        usual_units: said("For a day: (hub_available_units + hub_held_units) / 187."),
        spare_units: said("If there are any, `hub_available_units` + `hub_held_units` is not all.")
      }
    },
    bills: {
      description: "One row per bill.",
      primary: { bill: "bill_id" },
      dimensions: {
        ...texts("bill_id"),
        ...Object.fromEntries(
          ["subtotal", "tax", "tips", "total", "total_cents"].map((name) => [name, "number"])
        )
      }
    }
  }
});

/** What some amounts of a row come to, in dollars and cents. */
const sum = (row: Row, ...names: string[]): number =>
  Number(names.reduce((all, name) => all + Number(row[name]), 0).toFixed(2));

describe("the amounts of one row", () => {
  it("have ads that are shown more than they are clicked, and cost less than a dollar a click", async () => {
    const results = ["impressions", "clicks", "total_cost", "purchases", "sales"];
    const ads = await world.ask("ad_list", ["ad_id"], results);
    const clicked = ads.filter(({ clicks }) => Number(clicks) > 10);
    expect(clicked.length).toBeGreaterThan(ads.length / 3);
    for (const { impressions, clicks, total_cost: cost } of clicked) {
      expect(Number(clicks)).toBeLessThan(Number(impressions) / 20);
      expect(Number(cost) / Number(clicks)).toBeGreaterThan(0.2);
      expect(Number(cost) / Number(clicks)).toBeLessThan(1);
    }
    const paying = clicked.filter((ad) => Number(ad.sales) > Number(ad.total_cost));
    expect(paying.length).toBeGreaterThan(clicked.length / 2);
  });

  it.each([["store_id"], ["day"], ["store_id", "day"]])(
    "add up in a row for each %s",
    async (...by) => {
      const names = ["gross_sales", "discounts", "net_sales", "check_count", "guest_count"];
      const hours = ["total_hours", "overtime_hours", "regular_hours"];
      const spend = ["print_spend", "radio_spend", "total_spend"];
      const rows = await world.ask("store_days", by, [...names, ...hours, ...spend]);
      expect(rows.length).toBeGreaterThan(5);
      for (const row of rows) {
        expect(sum(row, "net_sales", "discounts")).toBeCloseTo(sum(row, "gross_sales"), 1);
        expect(sum(row, "overtime_hours", "regular_hours")).toBeCloseTo(sum(row, "total_hours"), 1);
        expect(sum(row, "print_spend", "radio_spend")).toBeCloseTo(sum(row, "total_spend"), 1);
        expect(Number(row.check_count)).toBeLessThanOrEqual(Number(row.guest_count));
      }
      const overtime = total(rows, "overtime_hours") / total(rows, "total_hours");
      expect(overtime).toBeLessThan(0.1);
    }
  );

  it("are what the model says they add up, each found by the words that stand for it", async () => {
    const units = (...names: string[]): string[] => names.map((name) => `hub_${name}_units`);
    const added: Array<[string, string[]]> = [
      ["hub_all_units", units("there", "coming")],
      ["hub_there_units", units("available", "shelf_transfer", "held")],
      ["hub_coming_units", units("inbound_working", "inbound_shipped")],
      ["hub_held_units", units("held_order", "held_move")],
      // Its name alone says it, and that it lies there like its parts.
      ["depot_total_quantity", ["depot_sellable_quantity", "depot_inbound_quantity"]]
    ];
    const spokenOf = ["usual_units", "spare_units"];
    const names = new Set([...added.flatMap(([all, parts]) => [all, ...parts]), ...spokenOf]);
    const rows = await world.ask("hub_stock", [...names]);
    expect(rows.length).toBeGreaterThan(10);
    for (const row of rows) {
      for (const [all, parts] of added) expect([all, sum(row, ...parts)]).toEqual([all, row[all]]);
    }
    const both = units("available", "held");
    for (const name of spokenOf) {
      expect(rows.every((row) => sum(row, name) === sum(row, ...both))).toBe(false);
    }
  });

  it("make a bill come to its lines, its tax and its tip, in dollars as in cents", async () => {
    const bills = await world.ask("bills", ["subtotal", "tax", "tips", "total", "total_cents"]);
    expect(bills.length).toBeGreaterThan(100);
    for (const row of bills) {
      expect(sum(row, "subtotal", "tax", "tips")).toBe(sum(row, "total"));
      expect(Number(row.total_cents)).toBe(Math.round(100 * Number(row.total)));
    }
  });
});
