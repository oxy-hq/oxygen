/** The database behind the made-up rows: its clock, its order of work, and what it hands back. */

import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { CLICKHOUSE_MACROS, fromClickHouse, withNamesQuoted } from "./clickhouse-words.js";
import { type Database, openDatabase } from "./database.js";
import { CHRISTMAS } from "./test-model.js";

vi.setConfig(BUSY_MACHINE);

// Without its own limit a connection that is closed too early would hold the tests up for ever.
it("closes in the middle of a question, and gives up those that wait", {
  timeout: 15_000
}, async () => {
  const database = await openDatabase(CHRISTMAS);
  const long =
    "SELECT count(*) FROM range(60000) a, range(60000) b WHERE (a.range * b.range) % 11 = 7";
  const asked = Promise.allSettled([database.read(long), database.read("SELECT 1")]);
  await new Promise((asking) => setTimeout(asking, 60));
  await database.close();
  expect((await asked).map(({ status }) => status)).toEqual(["rejected", "rejected"]);
});

describe("the database of made-up rows", () => {
  let database: Database;
  beforeAll(async () => {
    database = await openDatabase(CHRISTMAS);
    for (const macro of CLICKHOUSE_MACROS) await database.run(macro);
    await database.fill(
      "visits",
      [
        { name: "day", kept: "date", values: [20_801, 20_802, 20_812] },
        { name: "store", kept: "text", values: ["north", "south", null] },
        { name: "paid", kept: "number", values: [10.5, 20, 30] },
        { name: "at", kept: "datetime", values: [0, 1000, null] }
      ],
      3
    );
  });
  afterAll(() => database.close());

  const one = async (sql: string): Promise<unknown> => (await database.read(sql)).rows[0]?.[0];

  it("takes today for the day it is given, and leaves the word alone in a text", async () => {
    expect(await one("SELECT CAST(current_date AS VARCHAR)")).toBe("2026-12-25");
    expect(await one("SELECT CAST(today() AS VARCHAR)")).toBe("2026-12-25");
    expect(await one("SELECT epoch_ms(now()::TIMESTAMP)")).toBe(CHRISTMAS);
    expect(await one("SELECT 'not today() or now()'")).toBe("not today() or now()");
    expect(await one("-- the shop's\nSELECT today()::VARCHAR WHERE 'a' = 'a'")).toBe("2026-12-25");
    // A moment is in UTC and names no zone, wherever this machine is.
    const month =
      "/* a shop's */ SELECT date_trunc('month', now()) WHERE current_date > '2026-12-24'";
    expect(await one(month)).toBe("2026-12-01 00:00:00");
    expect(await one("SELECT localtimestamp")).toBe("2026-12-25 18:00:00");
  });

  it("gives numbers as numbers, exact ones and days as texts and nothing as nothing", async () => {
    const { columns, rows } = await database.read(
      "SELECT day, store, sum(paid) AS paid, count(*) AS visits FROM made_up.visits GROUP BY ALL ORDER BY day"
    );
    expect(columns).toEqual(["day", "store", "paid", "visits"]);
    expect(rows[0]).toEqual(["2026-12-14", "north", 10.5, 1]);
    expect(rows[2]?.[1]).toBeNull();
    const exact = await database.read("SELECT sum(2), 12.50, count(*), 0.5::DOUBLE");
    expect(exact.rows).toEqual([["2", "12.50", 1, 0.5]]);
    // Divided by nothing: a page gets that as JSON, which has no word for it, and a function as null, too.
    for (const plain of [false, true]) {
      const { rows: nothing } = await database.read("SELECT 0 / 0, 1 / 0, -1 / 0", [], plain);
      expect(nothing).toEqual([[null, null, null]]);
    }
  });

  it("reaches no file and no address, whatever a text names", async () => {
    const file = `read_text('${import.meta.filename}')`;
    await expect(database.read(`SELECT size FROM ${file}`)).rejects.toThrow(/disabled/);
    await expect(database.run("INSTALL httpfs")).rejects.toThrow(/disabled/);
  });

  it("does one thing after the other when many are asked for at once, also after one fails", async () => {
    const done: string[] = [];
    const ask = (name: string, sql: string): Promise<unknown> =>
      database.read(sql).then(
        () => done.push(name),
        () => done.push(`${name} failed`)
      );
    await Promise.all([
      ask("long", "SELECT sum(one * 2) FROM range(5000000) many(one)"),
      ask("wrong", "SELECT nothing FROM nowhere"),
      ask("last", "SELECT 2")
    ]);
    expect(done).toEqual(["long", "wrong failed", "last"]);
  });

  it.each([
    ["toYYYYMMDD(toDate('2026-12-14'))", 20_261_214],
    ["left(toString(toStartOfMonth(toDate('2026-12-14'))), 10)", "2026-12-01"],
    ["left(toString(toLastDayOfMonth('2026-02-14')), 10)", "2026-02-28"],
    ["toDayOfWeek(toDate('2026-12-25'))", 5],
    ["dateName('weekday', '2026-12-25')", "Friday"],
    ["toUInt32OrZero('no number')", 0],
    ["if(empty(''), 'none', 'some')", "none"],
    ["arrayStringConcat(arraySort(['b', 'a']), '-')", "a-b"],
    ["JSONExtractString(toJSONString({'town': 'Oak'}), 'town')", "Oak"],
    ["sumIf(paid, store = 'south') FROM made_up.visits FINAL", 20],
    ["argMax(store, paid) FROM made_up.visits", "south"],
    ["uniqExact(store) FROM made_up.visits SETTINGS final = 1", 2]
  ])("understands ClickHouse's %s", async (sql, answer) => {
    expect(await one(fromClickHouse(`SELECT ${sql}`))).toBe(answer);
  });

  it("reads a column called `at`, which is a word of its own here", async () => {
    const sql =
      "SELECT max(at) IS NULL FROM made_up.visits WHERE store = 'at' OR at > '1970-01-01'";
    for (const said of ["", "-- each store's\n", "/* a store's */ "]) {
      expect(await one(withNamesQuoted(said + sql))).toBe(false);
    }
    expect(withNamesQuoted("SELECT day AT TIME ZONE 'UTC'")).toBe("SELECT day AT TIME ZONE 'UTC'");
  });
});
