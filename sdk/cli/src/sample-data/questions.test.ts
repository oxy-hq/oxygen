/** Questions to the data model: which are answered, which are refused, and in what words. */

import { appendFileSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import type { Answer } from "../local-app/answers.js";
import type { DataCall } from "../local-app/calls.js";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { loadDataModel } from "./data-model.js";
import { type SampleData, sampleData } from "./index.js";
import { sentNames } from "./questions.js";
import {
  CHRISTMAS,
  numbers,
  type OwnModel,
  ownModel,
  ownWorld,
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
      dimensions: texts("item_number", "status"),
      measures: sums("on_hand")
    },
    visits: {
      description: "One row per item per day.",
      foreign: { item: "item_number" },
      dimensions: { item_number: "string", visited_on: "date" },
      measures: { ...sums("page_views"), stars: "avg" }
    },
    open_items: {
      description: "One row per item.",
      foreign: { item: "item_number" },
      dimensions: {
        item_number: "string",
        shelf: { type: "string", samples: ["front", "back room", "cellar"] }
      }
    }
  },
  filters: { open_items: [{ field: "shelf", eq: { value: "back room" } }] }
};

describe("a question to the data model", () => {
  const world = sharedWorld(SHOP);
  const ITEMS = { topic: "items", dimensions: ["items.item_number"] };

  it.each([
    ["semantic_topic_missing", { measures: ["items.on_hand"] }, "`topic` is required"],
    ["semantic_selection_empty", { topic: "items" }, "at least one of dimensions, measures"],
    [
      "semantic_compile_failed",
      { ...ITEMS, topic: "stock" },
      'validation error: Topic \'stock\' not found. Available: ["items", "open_items", "visits"]'
    ],
    [
      "semantic_compile_failed",
      { ...ITEMS, dimensions: ["items.colour"] },
      /^runtime error: .*colour/
    ],
    [
      "semantic_compile_failed",
      { ...ITEMS, filters: [{ field: "items.status", op: "eq", value: null }] },
      "runtime error: NULL filter value for 'items.status'"
    ],
    // `id` and `member` are how other engines call a field.
    [undefined, { ...ITEMS, order: [{ id: "items.status" }] }, "missing field `field`"],
    [undefined, { ...ITEMS, filters: [{ member: "items.status" }] }, "missing field `field`"]
  ])("is refused as the platform refuses it: %s, %j", async (code, question, says) => {
    const refusal = world.semantic(question);
    await expect(refusal).rejects.toMatchObject({ status: 400, code });
    await expect(refusal).rejects.toThrow(says);
  });

  it("may ask for an average whose file calls it `avg`, as the platform lets it", async () => {
    const rows = await world.ask("visits", ["item_number"], ["stars"]);
    expect(numbers(rows, "stars").every((stars) => stars > 0)).toBe(true);
  });

  it("is answered where a file has a number or a `true` for a text, as on the platform", async () => {
    const dimensions = { item_number: "string", shelf: { type: "string", samples: [1, true] } };
    const measures = { on_hand: { type: "sum", synonyms: [2026] } };
    const own = await ownWorld({ views: { items: { ...SHOP.views.items, dimensions, measures } } });
    expect(await own.ask("items", ["shelf"], ["on_hand"])).not.toEqual([]);
    await own.close();
  });

  it("is refused by Airhouse, and by no other, when its view keeps a query aside", async () => {
    const sql = "WITH kept AS MATERIALIZED (SELECT * FROM shop.items) SELECT * FROM kept";
    const views = { items: { ...SHOP.views.items, sql }, visits: SHOP.views.visits ?? {} };
    const [airhouse, other] = [
      await ownWorld({ views, database: "airhouse_managed" }),
      await ownWorld({ views, database: "postgres" })
    ];
    const refusal = airhouse.semantic(ITEMS);
    await expect(refusal).rejects.toMatchObject({ status: 400 });
    await expect(refusal).rejects.toThrow("the warehouse refuses `AS MATERIALIZED`");
    expect(await airhouse.ask("visits", ["item_number"])).not.toEqual([]);
    expect(await other.ask("items", ["item_number"])).not.toEqual([]);
    await Promise.all([airhouse.close(), other.close()]);
  });

  it("is sorted, cut and gone through page by page as it asks", async () => {
    const orders = [{ field: "items.on_hand", direction: "desc" }, { field: "items.item_number" }];
    const all = await world.ask("items", ["item_number"], ["on_hand"], { orders });
    expect(all.length).toBeGreaterThan(20);
    expect(numbers(all, "on_hand")).toEqual(numbers(all, "on_hand").sort((a, b) => b - a));
    const page = { orders, limit: 5, offset: 5 };
    expect(await world.ask("items", ["item_number"], ["on_hand"], page)).toEqual(all.slice(5, 10));
    // The measure that the platform adds to every view.
    const { rows } = await world.semantic({ topic: "items", measures: ["items.__oxy_row_count"] });
    expect(rows).toEqual([[all.length]]);
  });

  it("keeps what its topic filters every question by", async () => {
    const rows = await world.ask("open_items", ["item_number", "shelf"]);
    expect(setOf(rows, "shelf")).toEqual(new Set(["back room"]));
  });

  it("gets 10,000 rows at most, and is told that there were more", async () => {
    const dimensions = ["visits.item_number", "visits.visited_on"];
    const { rows, truncated } = await world.semantic({ topic: "visits", dimensions });
    expect([rows.length, truncated]).toEqual([10_000, true]);
    const few = await world.semantic({ topic: "visits", dimensions, limit: 3 });
    expect([few.rows.length, few.truncated]).toEqual([3, false]);
  });

  it("may have fields in ClickHouse's words", async () => {
    const world = await ownWorld({
      database: "clickhouse",
      views: {
        store_days: {
          description: "One row per store per day.",
          foreign: { store: "store_id" },
          dimensions: {
            store_id: "string",
            day: { type: "date", expr: "toDate(day)" },
            weekday: { type: "string", expr: "dateName('weekday', toDate(day))" }
          },
          measures: {
            net_sales: "sum",
            on_fridays: {
              type: "sum",
              expr: "net_sales",
              filters: [{ expr: "toDayOfWeek(toDate(day)) = 5" }]
            }
          }
        }
      }
    });
    const rows = await world.ask("store_days", ["weekday"], ["net_sales", "on_fridays"]);
    await world.close();
    expect(rows).toHaveLength(7);
    for (const { weekday, net_sales: all, on_fridays: fridays } of rows) {
      expect(fridays ?? 0).toBe(weekday === "Friday" ? all : 0);
    }
  });
});

it("a file of the data model that cannot be read is named", () => {
  const { workspace = "" } = ownModel(SHOP);
  appendFileSync(join(workspace, "semantics/views/items.view.yml"), "\n<<<<<<< HEAD\n");
  expect(() => loadDataModel(workspace)).toThrow(/semantics\/views\/items\.view\.yml: .+ line \d/);
});

it.each([
  ["semantics/views/items.view.yml", "entities", "null"],
  ["semantics/views/items.view.yml", "measures", '"on_hand"'],
  ["semantics/topics/items.topic.yml", "default_filters", "null"],
  ["config.yml", "databases", "null"]
])("%s is named when an entry of its `%s` is %s", (path, key, stray) => {
  const { workspace = "" } = ownModel(SHOP);
  const file = join(workspace, path);
  const text = readFileSync(file, "utf8").replace(`"${key}": [`, `"${key}": [${stray},`);
  writeFileSync(file, text);
  expect(() => loadDataModel(workspace)).toThrow(
    `${path}: an entry of \`${key}\` is empty, or only a word`
  );
});

it("a column of an answer is called by its member alone, as long as no two are alike", () => {
  const alike = ["items__status", "stores__status", "visits__visited_on__month"];
  expect(sentNames([...alike, "items__on_hand", "one"])).toEqual([...alike, "on_hand", "one"]);
});

describe("an app on made-up data", () => {
  let data: SampleData;
  beforeAll(async () => {
    data = await sampleData(ownModel(SHOP), { now: CHRISTMAS });
  });
  afterAll(() => data.close());

  const ask = (kind: DataCall["kind"], body: object, more = {}): Promise<Answer | undefined> =>
    data.answer({ kind, name: "query", method: "POST", path: "/", query: "", body, ...more });

  it("gets the names of columns that its address sends, and a sum as text", async () => {
    const body = { topic: "items", dimensions: ["items.item_number"], limit: 1 };
    const newer = { status: 200, json: { columns: ["item_number"] } };
    expect(await ask("semantic", body)).toMatchObject(newer);
    // The older address has a header row, and keeps the view's name.
    const older = { status: 200, json: { columns: ["items__item_number"] } };
    expect(await ask("semantic", body, { headerRow: true })).toMatchObject(older);
    const sum = await ask("sql", { sql: "SELECT sum(1) FROM shop.items" });
    expect(sum).toMatchObject({ json: { rows: [[expect.any(String)]] } });
    expect(data.gaps()).toEqual([]);
  });

  it("gets a refusal with the platform's status and code, which is no gap", async () => {
    const message = "`topic` is required";
    const json = { error: message, message, code: "semantic_topic_missing" };
    expect(await ask("semantic", {})).toEqual({ status: 400, json });
    expect(data.gaps()).toEqual([]);
  });

  it("says in one sentence what it could not answer, once however often it is asked", async () => {
    const sql = "SELECT no_such_function(shelf)\nFROM shop.items";
    expect((await ask("sql", { sql }))?.status).toBe(500);
    await ask("sql", { sql });
    expect(data.gaps()).toEqual([
      expect.stringMatching(/^query could not be answered: .*no_such_function[^\n]*$/)
    ]);
  });

  it("does not say of a question that the end cuts off that it could not answer it", async () => {
    const before = data.gaps();
    const long =
      "SELECT count(*) FROM range(60000) a, range(60000) b WHERE (a.range * b.range) % 11 = 7";
    const asked = [ask("sql", { sql: long }), ask("sql", { sql: "SELECT 1" })];
    await new Promise((asking) => setTimeout(asking, 60));
    await data.close();
    expect((await Promise.all(asked)).map((one) => one?.status)).toEqual([500, 500]);
    expect(data.gaps()).toEqual(before);
  });
});
