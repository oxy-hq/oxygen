/** Rows for the tables an app keeps for itself. */

import { beforeAll, describe, expect, it, vi } from "vitest";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { type OwnModel, ownWorld, type Row, setOf, sharedWorld, texts } from "./test-model.js";
import type { ColumnType, TableShape } from "./world.js";

vi.setConfig(BUSY_MACHINE);

const SHOP: OwnModel = {
  views: {
    items: {
      primary: { item: "item_number" },
      dimensions: {
        item_number: { type: "string", samples: ["CS-1001"] },
        item_name: "string",
        shelf: { type: "string", samples: ["Bakery", "Dairy", "Produce"] }
      }
    },
    stores: { primary: { store: "store_id" }, dimensions: texts("store_id", "store_name") }
  },
  files: {
    "src/settings.ts":
      "export const HOURS = `SELECT holds FROM settings WHERE name = 'opening_hours' AND kind = 'store'`;"
  }
};
const world = sharedWorld(SHOP);

/**
 * A table of the app: its columns with their types, a `?` where one may be empty, its key, and
 * the tables whose `id` its columns point at.
 */
function table(
  name: string,
  columns: Record<string, ColumnType | `${ColumnType}?` | string[]>,
  primaryKey: string[] = [],
  pointsAt: Record<string, string> = {}
): TableShape {
  return {
    name,
    columns: Object.entries(columns).map(([column, holds]) => ({
      name: column,
      ...(Array.isArray(holds)
        ? { type: "string", nullable: false, oneOf: holds }
        : { type: holds.replace("?", "") as ColumnType, nullable: holds.endsWith("?") }),
      unique: primaryKey.join() === column
    })),
    primaryKey,
    references: Object.entries(pointsAt).map(([column, to]) => ({
      column,
      table: to,
      toColumn: "id"
    }))
  };
}

const NOTES = table(
  "notes",
  {
    id: "integer",
    item_number: "string",
    store_id: "string",
    shelf: "string",
    state: ["open", "done"],
    written_on: "date",
    deleted_at: "datetime?"
  },
  ["id"]
);
const REPLIES = table(
  "note_replies",
  { id: "integer", note_id: "integer", body: "string" },
  ["id"],
  { note_id: "notes" }
);

describe("rows for the app's own tables", () => {
  let notes: Row[];
  let replies: Row[];
  beforeAll(async () => {
    notes = await world.rowsFor(NOTES, 30);
    replies = await world.rowsFor(REPLIES, 40);
  });

  it("are as many as were asked for, have a key each, point at rows that are there, and never change", async () => {
    expect([notes.length, replies.length]).toEqual([30, 40]);
    const ids = setOf(notes, "id");
    expect([ids.size, setOf(replies, "id").size]).toEqual([30, 40]);
    expect(replies.filter((row) => !ids.has(row.note_id))).toEqual([]);
    const other = await ownWorld(SHOP);
    await other.ask("items", ["item_number"]);
    expect(await other.rowsFor(NOTES, 30)).toEqual(notes);
    await other.close();
  });

  it("speak of the items and the stores of the data model, in its words", async () => {
    const items = setOf(await world.ask("items", ["item_number"]), "item_number");
    const stores = setOf(await world.ask("stores", ["store_id"]), "store_id");
    expect(setOf(notes, "item_number").size).toBeGreaterThan(5);
    for (const { item_number: item, store_id: store, shelf, written_on: day } of notes) {
      expect(items).toContain(item);
      expect(stores).toContain(store);
      expect(["Bakery", "Dairy", "Produce"]).toContain(shelf);
      expect(day).toMatch(/^2026-\d\d-\d\d$/);
    }
    expect(setOf(notes, "state")).toEqual(new Set(["open", "done"]));
  });

  it("happen on one day each, and not after now", async () => {
    const steps = { started_at: "datetime", submitted_at: "datetime", reviewed_at: "datetime" };
    const rounds = table(
      "shelf_rounds",
      { store_id: "string", business_date: "date", ...(steps as Record<string, ColumnType>) },
      ["store_id", "business_date"]
    );
    const rows = await world.rowsFor(rounds, 40);
    expect(rows.filter((row) => row.business_date === "2026-12-25").length).toBeGreaterThan(5);
    for (const { business_date: day, ...row } of rows) {
      const instants = Object.keys(steps).map((name) => String(row[name]));
      expect(instants.map((at) => at.slice(0, 10))).toEqual([day, day, day]);
      // It is six in the evening of the last day.
      expect(String(instants[2]) <= "2026-12-25T18:00:00.000Z").toBe(true);
    }
  });

  it("are the lines of a bill, which add up to it", async () => {
    const bills = await world.rowsFor(
      table("bills", { id: "integer", total_cents: "integer", tax_cents: "integer" }, ["id"]),
      10
    );
    const lines = await world.rowsFor(
      table(
        "bill_lines",
        { id: "integer", bill_id: "integer", line_no: "integer", amount_cents: "integer" },
        ["id"],
        { bill_id: "bills" }
      ),
      10
    );
    for (const { id, total_cents: all, tax_cents: tax } of bills) {
      const own = lines.filter((line) => line.bill_id === id);
      expect(own.map((line) => line.line_no)).toEqual(own.map((_, at) => at + 1));
      const sum = own.reduce((so, line) => so + Number(line.amount_cents), Number(tax));
      expect(sum).toBe(all);
    }
  });

  it("have what the app's own SQL asks for by its word, also where that is the key", async () => {
    // Also where another table that has such a column lends its words.
    for (const name of ["string" as const, ["closing_hours", "holidays"]]) {
      const settings = table("settings", { name, kind: "string" }, ["name"]);
      const rows = await world.rowsFor(settings, 6);
      expect(rows.filter((row) => row.name === "opening_hours")).toHaveLength(1);
      expect(setOf(rows, "kind")).toEqual(new Set(["store"]));
    }
  });

  it("come again in the words that programs have for it", async () => {
    const plans = table("plans", { id: "integer", recurrence: "string" }, ["id"]);
    const said = setOf(await world.rowsFor(plans, 40), "recurrence");
    expect(said).toEqual(new Set(["daily", "weekly", "monthly"]));
  });

  it("went wrong or are out of use seldom, wherever the word for it stands in the list", async () => {
    const words = ["archived", "failed", "sent", "queued"];
    const mails = table("mails", { id: "integer", status: words }, ["id"]);
    const rows = await world.rowsFor(mails, 150);
    const seldom = rows.filter(({ status }) => status === "archived" || status === "failed");
    expect(setOf(seldom, "status").size).toBe(2);
    expect(seldom.length).toBeLessThan(rows.length / 8);
  });

  it("name a device after what it is, and a job as people do", async () => {
    const devices = table("devices", {
      device_name: "string",
      job_title: "string",
      item_name: "string",
      note: "string"
    });
    for (const row of await world.rowsFor(devices, 20)) {
      expect(row.device_name).toMatch(/^[A-Z][a-z]+ device( \d+)?$/);
      expect(row.job_title).toMatch(/^(Manager|Shift lead|Crew)$/);
      expect(row.item_name).not.toMatch(/^Item/);
      expect(row.note).toMatch(/^[A-Z][a-z]+( [a-z]+){2,}$/);
    }
  });

  it("have a page for each day in a table that is about nothing but its days", async () => {
    const diary = table("diary", { written_on: "date", note: "string" }, ["written_on"]);
    const pages = await world.rowsFor(diary, 12);
    expect(setOf(pages, "written_on").size).toBe(pages.length);
    expect(setOf(pages, "note").size).toBeGreaterThan(1);
  });
});
