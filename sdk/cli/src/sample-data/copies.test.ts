/**
 * The platform's copy of an app's own tables, which the data model reads: what
 * a function saves is in the next answer.
 */

import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import type { DataCall } from "../local-app/calls.js";
import { BUSY_MACHINE, esbuild, handler } from "../testing/own-app.js";
import { type SampleData, sampleData } from "./index.js";
import {
  CHRISTMAS,
  numbers,
  type OwnModel,
  ownModel,
  ownWorld,
  type Row,
  setOf,
  sums,
  texts
} from "./test-model.js";

vi.setConfig(BUSY_MACHINE);

const TABLES = `
  CREATE TYPE mood AS ENUM ('calm', 'busy');
  CREATE TABLE stores (
    id text PRIMARY KEY, name text NOT NULL, opened date NOT NULL, mood mood NOT NULL
  );
  CREATE TABLE budgets (
    store_id text NOT NULL REFERENCES stores(id),
    month text NOT NULL CHECK (month ~ '^[0-9]{4}-[0-9]{2}$'),
    amount numeric NOT NULL CHECK (amount > 0),
    share numeric(5, 2),
    days int[] NOT NULL DEFAULT '{1,2}',
    saved_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (store_id, month)
  );
  CREATE TABLE menus (id text PRIMARY KEY, title text NOT NULL, agreement jsonb NOT NULL);
  CREATE TABLE menu_lines (
    menu_id text NOT NULL REFERENCES menus(id), line_no int NOT NULL, dish text NOT NULL,
    PRIMARY KEY (menu_id, line_no)
  );
  CREATE TABLE steps (
    dish_id text NOT NULL, line_no int NOT NULL, told text NOT NULL, PRIMARY KEY (dish_id, line_no)
  );
  CREATE TABLE dishes (id text PRIMARY KEY, name text NOT NULL, price numeric NOT NULL);
`;

const AMOUNT = { type: "sum", expr: "CAST(amount AS DOUBLE)" };
const SHOP: OwnModel = {
  views: {
    stores: {
      table: "oltp_shop.stores",
      primary: { store: "id" },
      dimensions: texts("id", "name")
    },
    budgets: {
      table: "oltp_shop.budgets",
      foreign: { store: "store_id" },
      dimensions: { store_id: "string", month: { type: "string", samples: ["2026-12"] } },
      measures: { amount: AMOUNT }
    },
    sales: {
      foreign: { store: "store_id" },
      dimensions: { sold_on: "date", ...texts("store_id") },
      measures: sums("net_sales")
    },
    dishes: {
      sql: "SELECT d.id, d.name, CAST(d.price AS DOUBLE) AS price FROM oltp_shop.dishes d",
      primary: { dish: "id" },
      dimensions: texts("id", "name")
    },
    steps: {
      table: "oltp_shop.steps",
      description: "How each dish is made: one row per line.",
      foreign: { dish: "dish_id" },
      dimensions: { ...texts("dish_id", "told"), line_no: "number" }
    },
    menus: {
      table: "oltp_shop.menus",
      primary: { menu: "id" },
      dimensions: texts("id", "title")
    },
    guests: {
      table: "oltp_front_desk.guests",
      primary: { guest: "id" },
      dimensions: texts("id", "name")
    }
  },
  files: {
    "public/migrations/0001_tables.sql": TABLES,
    "functions/set-budget.ts": handler(`
      const { store, month, amount } = JSON.parse(req.body);
      const sql = "INSERT INTO budgets (store_id, month, amount) VALUES ($1, $2, $3::text::numeric)" +
        " ON CONFLICT (store_id, month) DO UPDATE SET amount = excluded.amount";
      await ctx.oltp.exec(sql, [store, month, String(amount)]);
      return Response.json({ saved: true });`),
    "functions/set-and-ask.ts": handler(`
      return ctx.oltp.tx(async (tx: any) => {
        await tx.exec("UPDATE budgets SET amount = 7");
        const { rows } = await ctx.semantic.query({
          topic: "budgets", measures: ["budgets.amount"]
        });
        throw new Error("sum " + JSON.stringify(rows));
      });`),
    "functions/close-store.ts": handler(`
      const { store } = JSON.parse(req.body);
      await ctx.oltp.exec("DELETE FROM budgets WHERE store_id = $1", [store]);
      return Response.json({ closed: true });`),
    "functions/dishes.ts": handler(
      `return Response.json(await ctx.oltp.query("SELECT id, name FROM dishes"));`
    )
  },
  manifest: {
    migrations: { dir: "migrations" },
    functions: Object.fromEntries(
      ["set-budget", "set-and-ask", "close-store", "dishes"].map((name) => [
        name,
        { route: true, oltp: { enabled: true } }
      ])
    )
  }
};

let data: SampleData;
beforeAll(async () => {
  data = await sampleData(ownModel(SHOP), { now: CHRISTMAS, run: esbuild });
});
afterAll(() => data.close());

const ask = async (kind: DataCall["kind"], name: string, body: unknown) => {
  const method = "POST";
  const answer = await data.answer({ kind, name, method, path: `/${name}`, query: "", body });
  return { status: answer?.status, json: answer?.json as { rows?: Row[] }, thrown: answer?.thrown };
};
const call = (name: string, body: unknown = {}) => ask("function", name, body);

async function rowsOf(kind: "semantic" | "sql", body: object): Promise<Row[]> {
  const { json } = await ask(kind, kind, body);
  const { columns, rows } = json as unknown as { columns: string[]; rows: unknown[][] };
  return rows.map((row) => Object.fromEntries(columns.map((name, at) => [name, row[at]])));
}
const topic = (name: string, dimensions: string[], measures: string[] = []) =>
  rowsOf("semantic", {
    topic: name,
    dimensions: dimensions.map((one) => `${name}.${one}`),
    measures: measures.map((one) => `${name}.${one}`)
  });
const read = (sql: string) => rowsOf("sql", { sql });

const budgets = () => topic("budgets", ["store_id", "month"], ["amount"]);

describe("the platform's copy of an app's own tables", () => {
  it("names the stores by the keys that the app's own tables have", async () => {
    const stores = setOf(await topic("stores", ["id"]), "id");
    expect(stores.size).toBeGreaterThan(5);
    expect(setOf(await topic("sales", ["store_id"]), "store_id")).toEqual(stores);
    for (const store of stores) {
      const { status } = await call("set-budget", { store, month: "2031-01", amount: 5 });
      expect(status).toBe(200);
    }
  });

  it("holds what a function saved, and all else as it was", async () => {
    const before = await budgets();
    const { store_id: store, month } = before[3] as Row;
    await call("set-budget", { store, month, amount: 1234.5 });
    const after = await budgets();
    expect(after).toEqual(before.map((row, at) => (at === 3 ? { ...row, amount: 1234.5 } : row)));
    await call("close-store", { store });
    expect(setOf(await budgets(), "store_id")).not.toContain(store);
  });

  it("has every row that was made up, also lines that all had one number", async () => {
    const alone = await ownWorld(SHOP);
    for (const table of ["stores", "steps", "budgets"]) {
      const sql = `SELECT * FROM oltp_shop.${table}`;
      const made = await alone.read(sql);
      expect(made.length).toBeGreaterThan(5);
      expect(data.own.tables).toContainEqual({ name: table, rows: made.length });
    }
    await alone.close();
    const dishes = setOf(await topic("dishes", ["id"]), "id");
    const steps = await topic("steps", ["dish_id", "line_no"]);
    expect(steps.filter((step) => !dishes.has(step.dish_id))).toEqual([]);
  });

  it("knows nothing of what was not kept, and never waits for it", async () => {
    const before = await budgets();
    const { thrown } = await call("set-and-ask");
    const sum = numbers(before, "amount").reduce((all, one) => all + one, 0);
    expect(thrown).toContain(`sum [{"budgets__amount":${sum}}]`);
    expect(await budgets()).toEqual(before);
  });

  it("keeps each column as the platform does", async () => {
    const kinds = ["amount", "share", "days", "saved_at", "month"].map(
      (name) => `typeof(${name}) AS ${name}`
    );
    const [budget] = await read(`SELECT ${kinds.join()} FROM oltp_shop.budgets LIMIT 1`);
    expect(budget).toEqual({
      amount: "VARCHAR",
      share: "DECIMAL(5,2)",
      days: "INTEGER[]",
      saved_at: "TIMESTAMP WITH TIME ZONE",
      month: "VARCHAR"
    });
    const [store] = await read(
      "SELECT typeof(opened) AS opened, typeof(mood) AS mood FROM oltp_shop.stores LIMIT 1"
    );
    expect(store).toEqual({ opened: "DATE", mood: "VARCHAR" });
  });

  it("is made up where the app's table is empty, and where the table is another app's", async () => {
    expect(data.own.tables).toContainEqual(expect.objectContaining({ name: "menus", rows: 0 }));
    expect((await topic("menus", ["id"])).length).toBeGreaterThan(5);
    expect((await topic("guests", ["id"])).length).toBeGreaterThan(5);
  });

  it("gives the app's table the keys and the names of a view that is made from it", async () => {
    const { json } = await call("dishes");
    const byName = (one: Row, other: Row) => (String(one.id) < String(other.id) ? -1 : 1);
    const seen = await topic("dishes", ["id", "name"]);
    expect(seen.length).toBeGreaterThan(5);
    expect((json as unknown as Row[]).sort(byName)).toEqual(seen.sort(byName));
  });
});
