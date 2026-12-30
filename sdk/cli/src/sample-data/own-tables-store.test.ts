import { afterAll, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { Connection, Store } from "./own-tables-store.js";

vi.setConfig(BUSY_MACHINE);

let store: Store;

beforeAll(async () => {
  store = await Store.open("app_shop");
  await store.pg.exec(`CREATE TABLE stock (
    item text PRIMARY KEY,
    on_hand integer NOT NULL DEFAULT 0 CHECK (on_hand >= 0),
    cost numeric(8, 2),
    counted_at timestamptz
  )`);
});

beforeEach(async () => {
  await store.pg.exec("TRUNCATE stock; INSERT INTO stock (item, on_hand) VALUES ('tray', 3)");
});

afterAll(() => store.close());

/** One run of a function, and its two ways to send a statement. */
function newRun() {
  const own = new Connection(store);
  return {
    own,
    query: async (sql: string, params: unknown[] = []) => (await own.run(sql, params, true)).rows,
    exec: async (sql: string, params: unknown[] = []) => (await own.run(sql, params, false)).changed
  };
}

const LAMP = "INSERT INTO stock (item) VALUES ('lamp')";
const items = async () =>
  (await newRun().query("SELECT item FROM stock ORDER BY item")).map(({ item }) => item);

describe("one statement", () => {
  it("what one saves the next one reads, in the shapes the platform hands back", async () => {
    const { exec, query } = newRun();
    const saved = await exec(
      "INSERT INTO stock (item, on_hand, cost, counted_at) VALUES ($1, $2, $3::text::numeric, $4)",
      ["lamp", 12, "7.5", "2026-12-25T10:00:00Z"]
    );
    expect(saved).toBe(1);
    const read = "SELECT item, on_hand, cost::text, counted_at FROM stock WHERE item = $1";
    expect(await query(read, ["lamp"])).toEqual([
      { item: "lamp", on_hand: 12, cost: "7.50", counted_at: "2026-12-25T10:00:00.000000Z" }
    ]);
  });

  it("counts the rows it changed, and those it read when it changed none", async () => {
    const { exec } = newRun();
    expect(await exec("UPDATE stock SET on_hand = on_hand + 1")).toBe(1);
    expect(await exec("UPDATE stock SET on_hand = 0 WHERE item = 'none'")).toBe(0);
    expect(await exec("SELECT item FROM stock")).toBe(1);
  });

  it.each([
    [
      "SELECT on_hnd FROM stock",
      [],
      'query failed: [42703] column "on_hnd" does not exist (hint: Perhaps you meant to ' +
        'reference the column "stock.on_hand".)\nSQL: SELECT on_hnd FROM stock'
    ],
    ["SELECT $1::text", ["a", "b"], "this statement takes 1 parameter(s) but 2 were passed"],
    ["SELECT cost FROM stock", [], "result column `cost` has Postgres type `numeric`"],
    [
      "INSERT INTO stock (item, cost) VALUES ($1, $2) RETURNING item",
      ["lamp", 7.5],
      "cannot bind a number to parameter $2, which Postgres inferred as `numeric`"
    ]
  ])("is refused in the platform's words, before it does anything: %s", async (sql, args, says) => {
    await expect(newRun().query(sql, args)).rejects.toThrow(says);
    expect(await items()).toEqual(["tray"]);
  });
});

describe("a transaction", () => {
  it("keeps what it did when it commits, and nothing when it is rolled back", async () => {
    for (const [item, how] of [
      ["lamp", "COMMIT"],
      ["mug", "ROLLBACK"]
    ] as const) {
      const { own, exec } = newRun();
      await own.begin();
      await exec("INSERT INTO stock (item) VALUES ($1)", [item]);
      await own.end(how);
    }
    expect(await items()).toEqual(["lamp", "tray"]);
  });

  it("does not commit after a statement in it failed, and says which one", async () => {
    const { own, exec } = newRun();
    await own.begin();
    await exec(LAMP);
    await expect(exec("UPDATE stock SET on_hand = -1")).rejects.toThrow("[23514]");
    await expect(own.end("COMMIT")).rejects.toThrow(
      /an earlier statement failed and aborted this transaction.*\nSQL: UPDATE stock/s
    );
    expect(await items()).toEqual(["tray"]);
  });

  it("goes on after a value that was refused before it reached Postgres", async () => {
    const { own, exec } = newRun();
    await own.begin();
    await expect(exec("UPDATE stock SET cost = $1", [7.5])).rejects.toThrow("cannot bind");
    await exec(LAMP);
    await own.end("COMMIT");
    expect(await items()).toEqual(["lamp", "tray"]);
  });

  it("is rolled back when its run ends without ending it, and the run does no more", async () => {
    const { own, exec } = newRun();
    await own.begin();
    await expect(own.begin()).rejects.toThrow("a transaction is open already");
    await exec("DELETE FROM stock");
    await own.release();
    expect(await items()).toEqual(["tray"]);
    await expect(exec("DELETE FROM stock")).rejects.toThrow("the run of this function is over");
  });

  it("waits for the one before, and never opens when its run is over by then", async () => {
    const [first, second, third] = [newRun().own, newRun().own, newRun()];
    await first.begin();
    const waiting = second.begin();
    await second.release();
    const after = third.exec(LAMP);
    expect(await Promise.race([after, new Promise((soon) => setTimeout(soon, 20, "waits"))])).toBe(
      "waits"
    );
    await first.end("COMMIT");
    await expect(waiting).rejects.toThrow("the run of this function is over");
    expect(await after).toBe(1);
  });
});
