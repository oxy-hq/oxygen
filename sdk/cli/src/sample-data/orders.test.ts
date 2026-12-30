/** Orders: a person who opens one finds its lines, its dates and its sums in agreement. */

import { beforeAll, describe, expect, it, vi } from "vitest";
import { BUSY_MACHINE } from "../testing/own-app.js";
import {
  grouped,
  numbers,
  type Row,
  setOf,
  sharedWorld,
  sums,
  texts,
  total
} from "./test-model.js";

vi.setConfig(BUSY_MACHINE);

const world = sharedWorld({
  views: {
    items: {
      primary: { item: "item_number" },
      dimensions: { item_number: "string", last_po_date: "date", days_since_last_po: "number" },
      measures: {
        ...sums("units_on_order"),
        selling_price: "average",
        latest_cost: "max",
        previous_cost: "max"
      }
    },
    purchase_orders: {
      primary: { purchase_order: "po_number" },
      foreign: { supplier: "supplier_id" },
      dimensions: {
        ...texts("po_number", "supplier_id"),
        status: { type: "string", samples: ["open", "partly received", "received"] },
        is_open: "boolean",
        ordered_on: "date",
        received_on: "date",
        arrival_date: "date",
        lead_days: "number",
        arrived_vs_received_days: "number",
        date_moves: "number",
        receipt_count: "number"
      },
      measures: sums("quantity", "units_received", "extended_cost")
    },
    open_purchase_orders: {
      description: "One row per purchase order and item that is still open.",
      foreign: { purchase_order: "po_number", item: "item_number" },
      dimensions: texts("po_number", "item_number"),
      measures: sums("units_on_order")
    },
    order_lines: {
      description: "One row per item on each purchase order.",
      foreign: { purchase_order: "po_number", item: "item_number", supplier: "supplier_id" },
      dimensions: {
        ...texts("po_number", "item_number", "supplier_id"),
        status: { type: "string", samples: ["open", "partly received", "received"] },
        ordered_on: "date",
        expected_on: "date"
      },
      measures: {
        ...sums("quantity", "units_received", "units_remaining", "extended_cost"),
        unit_cost: "average",
        days_since_ordered: "average"
      }
    },
    // In a shop, an order is paid when it is made.
    orders: {
      primary: { order: "order_id" },
      dimensions: { order_id: "string", ordered_on: "date" }
    },
    payments: {
      primary: { payment: "payment_id" },
      foreign: { order: "order_id" },
      dimensions: { ...texts("payment_id", "order_id"), paid_on: "date" }
    }
  }
});

const dayOf = (day: unknown): number => Date.parse(String(day).slice(0, 10)) / 86_400_000;
const daysAgo = (day: unknown): number => dayOf("2026-12-25") - dayOf(day);
/** Orders are open for some weeks at most. */
const OPEN_FOR = 75;

describe("the lines of orders to suppliers", () => {
  let lines: Row[];
  let orders: Map<unknown, Row[]>;
  beforeAll(async () => {
    const said = ["po_number", "item_number", "supplier_id", "status", "ordered_on", "expected_on"];
    const amounts = ["quantity", "units_received", "units_remaining", "unit_cost", "extended_cost"];
    lines = await world.ask("order_lines", said, [...amounts, "days_since_ordered"]);
    orders = grouped(lines, "po_number");
  });

  it("have one supplier, one status and one set of dates on each order", () => {
    expect(orders.size).toBeGreaterThan(100);
    expect(lines.length).toBeGreaterThan(orders.size);
    for (const own of orders.values()) {
      for (const name of ["supplier_id", "status", "ordered_on", "expected_on"]) {
        expect(setOf(own, name).size).toBe(1);
      }
    }
  });

  it("come by the case, and what came and what is to come is what was ordered", () => {
    for (const { quantity, units_received: came, units_remaining: left } of lines) {
      expect(Number(quantity) % 12).toBe(0);
      expect(Number(came) + Number(left)).toBe(Number(quantity));
    }
    const part = lines.filter((row) => Number(row.units_received) && Number(row.units_remaining));
    expect(part.length).toBeGreaterThan(0);
  });

  it("cost what so many at so much each come to, and less than the item sells for", async () => {
    const items = await world.ask("items", ["item_number"], ["selling_price"]);
    const sold = new Map(items.map((row) => [row.item_number, Number(row.selling_price)]));
    for (const { item_number: item, quantity, unit_cost: price, extended_cost: cost } of lines) {
      expect(Number(cost)).toBeCloseTo(Number(quantity) * Number(price), 1);
      expect(Number(price)).toBeLessThan((sold.get(item) as number) / 2);
    }
  });

  it("come to what the list of orders says", async () => {
    const amounts = ["quantity", "units_received", "extended_cost"];
    const list = await world.ask("purchase_orders", ["po_number"], amounts);
    expect(list.length).toBe(orders.size);
    for (const { po_number: order, ...said } of list) {
      const own = orders.get(order) ?? [];
      expect(amounts.map((name) => Number(said[name]))).toEqual(
        amounts.map((name) => total(own, name))
      );
    }
  });

  it("have a status, a flag, receipts and a time it took that fit what came", async () => {
    const days = ["lead_days", "arrived_vs_received_days"];
    const dates = ["ordered_on", "arrival_date", "received_on"];
    const said = ["po_number", "status", "is_open", "receipt_count", "date_moves"];
    const list = await world.ask(
      "purchase_orders",
      [...said, ...days, ...dates],
      ["units_received"]
    );
    expect(setOf(list, "status")).toEqual(new Set(["open", "partly received", "received"]));
    for (const { status, lead_days: took, arrived_vs_received_days: late, ...order } of list) {
      expect(order.is_open).toBe(status !== "received");
      const nothing = [took === null, !order.receipt_count, !Number(order.units_received)];
      expect(nothing).toEqual(nothing.map(() => status === "open"));
      const [made, due, came] = dates.map((name) => daysAgo(order[name])) as [
        number,
        number,
        number
      ];
      expect([took, late]).toEqual(status === "open" ? [null, null] : [made - came, due - came]);
    }
    // What went wrong is few orders, or the business would look broken.
    expect(list.filter((order) => order.date_moves).length).toBeLessThan(list.length / 3);
  });

  it("are as old as their date says, late in some cases, and long since come when old", () => {
    for (const { ordered_on: on, expected_on: due, days_since_ordered: age } of lines) {
      expect(daysAgo(on)).toBe(Number(age));
      expect(daysAgo(due)).toBeLessThan(daysAgo(on));
    }
    const open = lines.filter(({ units_remaining: left }) => Number(left) > 0);
    expect(new Set(open.map(({ expected_on: due }) => daysAgo(due) > 0)).size).toBe(2);
    expect(Math.max(...numbers(open, "days_since_ordered"))).toBeLessThanOrEqual(OPEN_FOR);
  });

  it("are what the list of items says is on order", async () => {
    const said = ["item_number", "last_po_date", "days_since_last_po"];
    const items = await world.ask("items", said, ["units_on_order"]);
    const open = await world.ask("open_purchase_orders", ["item_number"], ["units_on_order"]);
    const ofItem = new Map(open.map((row) => [row.item_number, row.units_on_order]));
    for (const { item_number: item, units_on_order: units, ...last } of items) {
      expect(Number(units)).toBe(Number(ofItem.get(item) ?? 0));
      expect(daysAgo(last.last_po_date)).toBe(last.days_since_last_po);
    }
    expect(total(items, "units_on_order")).toBeGreaterThan(0);
  });
});

it("a list of open orders holds those of the last weeks, and no other", async () => {
  const [all, open] = [
    await world.ask("purchase_orders", ["po_number", "ordered_on"]),
    await world.ask("open_purchase_orders", ["po_number"])
  ];
  const recent = all.filter(({ ordered_on: on }) => daysAgo(on) <= OPEN_FOR);
  expect(recent.length).toBeGreaterThan(10);
  expect(setOf(open, "po_number")).toEqual(setOf(recent, "po_number"));
});

it("each order in a shop has one payment, on its own day", async () => {
  const payments = await world.ask("payments", ["payment_id", "order_id", "paid_on"]);
  const orders = await world.ask("orders", ["order_id", "ordered_on"]);
  expect(setOf(payments, "order_id").size).toBe(payments.length);
  const madeOn = new Map(orders.map((row) => [row.order_id, row.ordered_on]));
  for (const { order_id: order, paid_on: day } of payments) expect(day).toBe(madeOn.get(order));
});

it("a price is near what it was before, some have not moved, and not all goods earn alike", async () => {
  const items = await world.ask(
    "items",
    ["item_number"],
    ["selling_price", "latest_cost", "previous_cost"]
  );
  const ratio = (of: string, to: string) => items.map((row) => Number(row[of]) / Number(row[to]));
  const moves = ratio("latest_cost", "previous_cost");
  expect([Math.min(...moves) > 0.85, Math.max(...moves) < 1.16]).toEqual([true, true]);
  const same = moves.filter((move) => move === 1).length;
  expect([same > 0, same < items.length / 2]).toEqual([true, true]);
  const parts = ratio("latest_cost", "selling_price");
  expect(Math.max(...parts) - Math.min(...parts)).toBeGreaterThan(0.05);
});
