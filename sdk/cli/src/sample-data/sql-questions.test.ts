/** SQL a page or a function sends itself, in either of two dialects, with a data model behind it or without. */

import { describe, expect, it, vi } from "vitest";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { grouped, type Row, setOf, sharedWorld, sums, texts, total } from "./test-model.js";

vi.setConfig(BUSY_MACHINE);

describe("SQL beside a data model", () => {
  const world = sharedWorld({
    database: "clickhouse",
    views: {
      stores: { primary: { store: "store_id" }, dimensions: texts("store_id", "store_name") },
      store_days: {
        description: "One row per store per day.",
        foreign: { store: "store_id" },
        dimensions: { store_id: "string", day: "date" },
        measures: sums("net_sales", "visit_count")
      }
    }
  });

  it("reads the very rows the data model's questions read", async () => {
    const told = await world.ask("store_days", ["store_id"], ["net_sales"]);
    const sent = await world.read(
      "SELECT store_id, round(sum(net_sales), 2) AS net_sales FROM shop.store_days GROUP BY 1"
    );
    const text = (rows: Row[]) =>
      rows.map((row) => [row.store_id, Number(row.net_sales).toFixed(2)].join(" ")).sort();
    expect(text(sent)).toEqual(text(told));
  });

  it("may be written in ClickHouse's words", async () => {
    const rows = await world.read(`
      SELECT toStartOfMonth(toDate(day)) AS month, sumIf(net_sales, store_id != '') AS sales,
        uniqExact(store_id) AS stores
      FROM shop.store_days FINAL WHERE toDate(day) >= subtractDays(today(), 60)
      GROUP BY month ORDER BY month LIMIT 10 SETTINGS max_threads = 1`);
    expect(rows.length).toBeGreaterThan(1);
    expect(rows.every((row) => Number(row.sales) > 0 && Number(row.stores) > 1)).toBe(true);
  });

  it("gives a sum of whole numbers as a number, which it is of ClickHouse alone", async () => {
    const sql = "SELECT sum(1) AS n FROM shop.store_days";
    const [told] = await world.ask("store_days", [], ["visit_count"]);
    const { rows } = await world.sql({ sql, database: "elsewhere" });
    const given = [told?.visit_count, (await world.read(sql))[0]?.n, rows[0]?.[0]];
    expect(given.map((one) => typeof one)).toEqual(["number", "number", "string"]);
  });

  it("gets a column the data model does not have, by its name", async () => {
    const rows = await world.read(
      "SELECT store_id, is_holiday FROM shop.store_days WHERE is_holiday"
    );
    expect(setOf(rows, "is_holiday")).toEqual(new Set([true]));
  });

  it("finds the days of each table kept as it compares them there", async () => {
    const rows = await world.read(`
      WITH sold AS (
        SELECT store_id, sum(net) AS net, min(day) AS first FROM till.sales
        WHERE day >= 20261127 GROUP BY store_id
      ), worked AS (
        SELECT store_id, sum(hours) AS hours, min(day) AS first FROM till.shifts
        WHERE day >= '2026-11-27' GROUP BY store_id
      )
      SELECT s.net, w.hours, s.first AS as_number, w.first AS as_day
      FROM sold s JOIN worked w ON w.store_id = s.store_id`);
    expect(rows.length).toBeGreaterThan(1);
    for (const { net, hours, as_number: number, as_day: day } of rows) {
      expect(Number(net) * Number(hours)).toBeGreaterThan(0);
      expect(number).toBeGreaterThanOrEqual(20_261_127);
      expect(String(day)).toMatch(/^2026-1[12]-\d\d/);
    }
    // Also a day that the data model has as a date.
    const [{ n } = {}] = await world.read(
      "SELECT count(*) AS n FROM shop.store_days WHERE day >= 20261127"
    );
    expect(Number(n)).toBeGreaterThan(0);
  });

  it("is told what its parameters say", async () => {
    const [{ store } = {}] = await world.read("SELECT min(store_id) AS store FROM shop.stores");
    const { rows } = await world.sql({
      sql: "SELECT DISTINCT store_id FROM shop.stores WHERE store_id = {{ params.store | sqlquote }}",
      params: { store }
    });
    expect(rows).toEqual([[store]]);
  });

  it("that this machine cannot run is no fault of the app's, and says so", async () => {
    for (const sql of ["SELECT FROM WHERE", "SELECT sipHash64(store_id) FROM shop.stores"]) {
      await expect(world.read(sql)).rejects.toThrow(/^this SQL cannot be run here: /);
    }
  });
});

describe("rows that the app's functions add", () => {
  const world = sharedWorld({
    views: {},
    manifest: { airhouseMigrations: { dir: "warehouse" } },
    files: {
      "warehouse/1.sql": `CREATE OR REPLACE VIEW shop_app.budgets AS
          SELECT for_month AS month, arg_max(budget, noted_at) AS budget,
            arg_max(note, noted_at) AS note
          FROM shop_app.entries -- each Save is a row of its own; none is changed
          WHERE NOT is_undone GROUP BY for_month;
        CREATE VIEW shop_app.per_item AS
          SELECT item, count(*) AS orders FROM shop_app.ordered GROUP BY item;`
    }
  });
  const seen = () => world.read("SELECT month, budget, note FROM shop_app.budgets");

  it("are in their table and in the app's own view of it, among the made-up ones", async () => {
    const before = await seen();
    // A month is no day, and a budget may have cents: neither fits what was made up.
    const [month, budget] = ["2026-12", 700.5];
    for (const [at, note] of ["first", "second"].entries()) {
      const row = { for_month: month, budget, note, is_undone: false, noted_at: `2026-12-2${at}` };
      world.add("shop_app.entries", [row]);
      const after = (await seen()).filter((one) => one.month);
      expect(after.filter((one) => one.month === month)).toEqual([{ month, budget, note }]);
      expect(after).toHaveLength(before.length + 1);
    }
    const [{ n } = {}] = await world.read("SELECT count(*) AS n FROM shop_app.entries");
    // The made-up rows of a view that adds up are sums already.
    const [{ most } = {}] = await world.read("SELECT max(orders) AS most FROM shop_app.per_item");
    expect([Number(n), Number(most) > 1]).toEqual([40 + 2, true]);
  });

  it("are kept once, however often they are read, with every column they bring", async () => {
    const tables = async () => await world.read("SELECT count(*) AS n FROM duckdb_tables()");
    const save = async (row: Row) => {
      world.add("shop_app.entries", [{ for_month: "2027-01", ...row }]);
      await seen();
      return tables();
    };
    expect(await save({ note: "third" })).toEqual(await save({ note: "fourth", colour: "red" }));
    const sql = "SELECT note, colour FROM shop_app.entries WHERE for_month = '2027-01' ORDER BY 1";
    expect(await world.read(sql)).toEqual([
      { note: "fourth", colour: "red" },
      { note: "third", colour: null }
    ]);
  });
});

describe("SQL of an app without a data model", () => {
  const OPEN = `SELECT t.id, t.subject, a.name AS agent
    FROM help.tickets t JOIN help.agents a ON a.id = t.agent_id
    WHERE t.state = 'waiting' AND t.opened_at >= '2026-11-01'`;
  const PER_AGENT =
    "SELECT agent_id, count(*) AS n, avg(minutes) AS usual FROM help.tickets GROUP BY 1 ORDER BY 1";
  const STATES = `WITH seen AS (SELECT id, state AS now_in FROM help.tickets)
    SELECT now_in, count(*) AS n FROM seen WHERE now_in IN ('closed', 'waiting') GROUP BY 1 ORDER BY 1`;
  /** Books that another system's rows are copied into. */
  const ITEMS = "SELECT id, name, vendor_ref__name AS vendor FROM books.items ORDER BY 1";
  const LINES = `
    SELECT b.id AS bill, b.txn_date AS day, l.line_detail__qty AS qty,
      json_extract_string(l.line_detail__item_ref, '$.value') AS item
    FROM books.bills__line l JOIN books.bills b ON b._copy_id = l._copy_parent_id`;
  /** Two tables that are joined by a campaign and by one of two words. */
  const CLICKS = `SELECT s.network, s.campaign_id, sum(s.clicks) AS clicks
    FROM ads.seen s JOIN ads.budgets b ON b.network = s.network AND b.campaign_id = s.campaign_id
    WHERE s.network IN ('search', 'social') GROUP BY 1, 2`;
  /** Its conditions are put together by a function, so no file shows them. */
  const LEDGER = "SELECT side, amount FROM books.ledger";
  const written = [OPEN, PER_AGENT, STATES, ITEMS, LINES, CLICKS, LEDGER].map(
    (sql) => `const sql = \`${sql}\`;`
  );
  const world = sharedWorld({ views: {}, files: { "src/queries.ts": written.join("\n") } });

  it("fails for a mistake in it as the platform fails, in the same words", async () => {
    const unjoined = "SELECT t.id, a.name FROM help.tickets t";
    await expect(world.read(unjoined)).rejects.toThrow(/^Binder Error: .*"a" not found/);
    await expect(world.read("SELECT FROM WHERE")).rejects.toThrow(/syntax error/);
  });

  it("finds its words and the other half of each join, and counts the same in every text", async () => {
    const rows = await world.read(OPEN);
    expect(rows.length).toBeGreaterThan(0);
    expect(rows.every(({ agent }) => typeof agent === "string")).toBe(true);
    const states = await world.read(STATES);
    expect(states.map((row) => row.now_in)).toEqual(["closed", "waiting"]);
    const [{ n } = {}] = await world.read("SELECT count(*) AS n FROM help.tickets");
    expect([total(states, "n"), total(await world.read(PER_AGENT), "n")]).toEqual([n, n]);
  });

  it("finds the words that no file tells of, each in rows of its own", async () => {
    const [sums = {}] = await world.read(`SELECT sum(amount) AS total,
      sum(amount) FILTER (WHERE side = 'debit') AS debit,
      sum(amount) FILTER (WHERE side = 'credit') AS credit FROM books.ledger`);
    const [debit, credit] = [Number(sums.debit), Number(sums.credit)];
    expect([debit > 0, credit > 0]).toEqual([true, true]);
    expect(debit + credit).toBeCloseTo(Number(sums.total), 2);
  });

  it("finds every table it asks for, and the one behind the star of a part", async () => {
    const all = await world.read(`SELECT table_schema || '.' || table_name AS name
      FROM information_schema.tables WHERE name IN ('till.paid', 'till.owed') ORDER BY 1`);
    expect(all.map(({ name }) => name)).toEqual(["till.owed", "till.paid"]);
    const rows = await world.read(`SELECT o.due_on FROM (SELECT t.* FROM till.owed t) o
      UNION ALL SELECT due_on FROM till.paid`);
    expect(rows.every((row) => row.due_on)).toBe(true);
  });

  it("has a campaign once in each network, not once in each of more than there are", async () => {
    expect(setOf(await world.read(CLICKS), "network")).toEqual(new Set(["search", "social"]));
    const rows = await world.read("SELECT network, campaign_id FROM ads.budgets");
    const pairs = rows.map((row) => [row.network, row.campaign_id].join(" "));
    expect(pairs.filter((pair, at) => pairs.indexOf(pair) !== at)).toEqual([]);
  });

  it("has a number where a text falls back on one", async () => {
    const [{ next } = {}] = await world.read(
      "SELECT COALESCE(MAX(batch), 0) + 1 AS next FROM help.loads"
    );
    expect(next).toBeGreaterThan(1);
  });

  it("does not take the clock's own words for columns", async () => {
    const sql = "SELECT * FROM help.rota WHERE day <= current_date AND from_time < localtimestamp";
    const [row = {}] = await world.read(sql);
    expect(Object.keys(row).sort()).toEqual(["day", "from_time"]);
  });

  it("answers many at once as it answers one by one", async () => {
    const sent = [PER_AGENT, STATES, ITEMS, "SELECT colour FROM help.badges ORDER BY 1"];
    const one: Row[][] = [];
    for (const text of sent) one.push(await world.read(text));
    const all = await Promise.all([...sent, ...sent, ...sent].map((text) => world.read(text)));
    all.forEach((rows, at) => {
      expect(rows).toEqual(one[at % sent.length]);
    });
  });

  it("calls an item by one code, in its own table and on every bill", async () => {
    const items = await world.read(ITEMS);
    expect(setOf(items, "name").size).toBe(items.length);
    const known = setOf(items, "id");
    const bills = grouped(await world.read(LINES), "bill");
    expect(bills.size).toBeGreaterThan(20);
    for (const lines of bills.values()) {
      expect(setOf(lines, "day").size).toBe(1);
      for (const { item } of lines) expect(known).toContain(item);
    }
    expect([...bills.values()].some((lines) => lines.length > 1)).toBe(true);
  });
});
