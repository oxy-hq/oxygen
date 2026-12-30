import { describe, expect, it } from "vitest";
import { both, type Changes, checkOf, instead, lineOf, shopWith } from "../made-up.js";
import { breaksSomething } from "./check-model.js";
import type { Failing } from "./failures.js";

const APP = "apps/order-plan/page/main.js";
const SALES = "semantics/views/item_sales.view.yml";
const ITEMS = "semantics/views/items.view.yml";
const STOCK = "semantics/views/stock_on_hand.view.yml";
const CONFIG = "config.yml";

const asked = (faults: readonly Failing[]): string[] => faults.flatMap((fault) => fault.asked);

describe("a change to the data model, against the live one", () => {
  it("finds a question that no data model answers in a change to the app alone", async () => {
    const change = { [APP]: instead("item_sales.units_sold", "item_sales.units_returned") };
    const { willFail, waiting } = await checkOf(change);
    expect(asked(willFail)).toEqual(["item_sales.units_returned"]);
    expect(waiting).toEqual([]);
  });

  it("sees a change that is in the JSON of an app alone", async () => {
    const UNITS = "apps/order-plan/page/units.json";
    const app = (text: string) =>
      `import units from "./units.json";\n${instead('["item_sales.units_sold"]', "units")(text)}`;
    const live = { [APP]: app, [UNITS]: '["item_sales.units_sold"]' };
    const { willFail } = await checkOf({ [UNITS]: '["item_sales.units_lost"]' }, live);
    expect(asked(willFail)).toEqual(["item_sales.units_lost"]);
  });

  it("holds the numbers against the live ones when the folder of the data model moved", async () => {
    const other = { [SALES]: instead("expr: units\n", "expr: returned\n") };
    const { changed } = await checkOf(moved(/^(?=semantics|config)/, "shop/", other));
    expect(changed.flatMap(({ fields }) => fields)).toEqual(["item_sales.units_sold"]);
  });

  it("knows a file again that the platform refuses already, wherever it moved", async () => {
    const wrong = { [SALES]: instead("type: date", "type: dayish") };
    const [file, folder] = [/^semantics\/views\/(?=item_sales)/, /^(?=semantics|config)/];
    for (const change of [moved(file, "semantics/more/", wrong), moved(folder, "shop/", wrong)]) {
      const { broken } = await checkOf(change, wrong);
      expect(broken).toMatchObject([{ name: "item_sales", already: true }]);
    }
  });

  describe("where the folder of an app moved", () => {
    const moves = (changes: Changes): Changes =>
      moved(/^apps\/order-plan\//, "apps/orders/", changes);

    it("knows the app again: what fails in the live one too is neither new nor fixed", async () => {
      const wrong = { [APP]: instead("item_sales.units_sold", "item_sales.units_returned") };
      const { willFail, repaired } = await checkOf(moves(wrong), wrong);
      expect(willFail).toMatchObject([{ asked: ["item_sales.units_returned"], already: true }]);
      expect(repaired).toEqual([]);
    });

    it("tells two with one slug apart by their organizations", async () => {
      const app = (dir: string, orgSlug: string, measure: string): Changes => ({
        [`${dir}/oxy-app.json`]: JSON.stringify({ slug: "supply", orgSlug }),
        [`${dir}/src/main.tsx`]: `import { useSemanticQuery } from "@oxy-hq/sdk";
          useSemanticQuery({ topic: "sales", measures: ["item_sales.${measure}"] });`
      });
      const both = (top: string): Changes => ({
        ...app(`${top}apps/supply`, "corner-shop", "units_sold"),
        ...app(`${top}demo/supply`, "second-shop", "units_lost")
      });
      const gone = Object.fromEntries(Object.keys(both("")).map((path) => [path, undefined]));
      const { willFail, repaired } = await checkOf({ ...gone, ...both("all/") }, both(""));
      expect(willFail).toMatchObject([{ asked: ["item_sales.units_lost"], already: true }]);
      expect(repaired).toEqual([]);
    });

    it("does not take another app with its slug, which was there before, for it", async () => {
      const twin = { "demo/oxy-app.json": '{ "slug": "order-plan" }' };
      const renamed = { [STOCK]: instead("- name: units_on_hand", "- name: on_hand") };
      const stillAsked = async (change: Changes) =>
        asked((await checkOf({ ...change, ...renamed }, twin)).stillAsked);
      const follows = moves({ [APP]: instead("units_on_hand", "on_hand") });
      expect(await stillAsked(follows)).toEqual(["stock_on_hand.units_on_hand"]);
      expect(await stillAsked(without("apps/"))).toEqual([]);
    });
  });

  it("names each app that shares the code of a place", async () => {
    const app = (slug: string) => ({
      [`apps/${slug}/oxy-app.json`]: JSON.stringify({ slug, name: slug }),
      [`apps/${slug}/src/main.tsx`]:
        'import { useNames } from "../../shared/names";\nexport const Page = () => useNames();'
    });
    const names = `import { useSemanticQuery } from "@oxy-hq/sdk";
      export const useNames = () => useSemanticQuery({ topic: "stock", dimensions: ["items.called"] });`;
    const shared = { "apps/shared/names.ts": names, ...app("hours"), ...app("shelves") };
    const { willFail } = await checkOf(shared);
    expect(willFail.map(({ at }) => at.map((where) => where.app.name))).toEqual([
      ["hours", "shelves"]
    ]);
  });

  it("knows which apps this branch leaves alone, down to their styles", async () => {
    const isUntouched = async (path: string) =>
      (await checkOf({ [path]: "p { margin: 0 }" })).apps.map(({ untouched }) => untouched);
    expect(await isUntouched("apps/order-plan/page/more.css")).toEqual([false]);
    expect(await isUntouched("apps/order-plan-2/page/more.css")).toEqual([true]);
  });

  it("has the app wait for what only this branch has, with the SQL that brings it", async () => {
    const SQL = "sql/sales.sql";
    const table = (more: string) =>
      `CREATE TABLE shop.item_sales AS SELECT item_number, units${more} FROM shop.receipts;`;
    const orders = "  - name: orders\n    type: sum\n    expr: orders\n  - name: net_sales";
    const change = {
      [SQL]: table(", 1 AS orders"),
      [SALES]: instead("  - name: net_sales", orders),
      [APP]: instead('["item_sales.units_sold"]', '["item_sales.units_sold", "item_sales.orders"]')
    };
    const { willFail, unfilled, waiting } = await checkOf(change, { [SQL]: table("") });
    expect([willFail, unfilled]).toEqual([[], []]);
    expect(waiting).toMatchObject([{ asked: ["item_sales.orders"], runFirst: [SQL] }]);
  });

  it("names what the build that is live goes on asking for, where both sides changed", async () => {
    const change = {
      [STOCK]: instead("- name: units_on_hand", "- name: on_hand"),
      [APP]: instead("units_on_hand", "on_hand")
    };
    const { willFail, waiting, stillAsked } = await checkOf(change);
    expect([willFail, asked(waiting)]).toEqual([[], ["stock_on_hand.on_hand"]]);
    expect(stillAsked).toMatchObject([
      { asked: ["stock_on_hand.units_on_hand"], at: [{ path: APP, app: { name: "Order plan" } }] }
    ]);
    // What the new build asks for as well is told as what it is, and an app that goes has no new build.
    expect((await checkOf({ [STOCK]: change[STOCK] })).stillAsked).toEqual([]);
    const gone = { ...without("apps/"), [STOCK]: change[STOCK] };
    expect((await checkOf(gone)).stillAsked).toEqual([]);
  });

  describe("where new SQL leaves a column out of its table", () => {
    const SQL = "sql/tables.sql";
    const CREATE = "CREATE OR REPLACE TABLE shop.item_sales AS";
    const sales = (units: string, how = CREATE): Changes => ({
      [SQL]: `${how} SELECT item_number, sale_date, net_sales, ${units} FROM shop.receipts;`
    });

    it("fails what reads it, and calls that no changed number", async () => {
      const { willFail, changed } = await checkOf(sales("units AS sold"), sales("units"));
      expect(willFail).toMatchObject([
        {
          asked: ["item_sales.units_sold"],
          why: "it reads the column `units`, and sql/tables.sql leaves that out from its next run on",
          file: { path: SALES, line: lineOf(shopWith(), SALES, "expr: units\n") },
          already: false
        }
      ]);
      expect(changed).toEqual([]);
    });

    it("fails every question to a view that names it in SQL of its own", async () => {
      const counts = (units: string): Changes => ({
        [SQL]: `CREATE TABLE shop.stock_counts AS SELECT item_number, place, ${units} FROM shop.counts`
      });
      const { willFail } = await checkOf(counts("units AS counted"), counts("units"));
      expect(asked(willFail).sort()).toEqual([
        "stock_on_hand.item_number",
        "stock_on_hand.units_on_hand"
      ]);
    });

    it("fails what reads it from a table that several queries fill together", async () => {
      const several = (name: string): Changes => ({
        [SQL]: `${CREATE}
          SELECT * FROM (SELECT item_number, sale_date, net_sales, units AS ${name} FROM shop.tills)
          UNION ALL
          SELECT * FROM (SELECT item_number, sale_date, net_sales, units FROM shop.orders)`
      });
      const { willFail } = await checkOf(several("sold"), several("units"));
      expect(willFail).toMatchObject([{ asked: ["item_sales.units_sold"] }]);
      expect(willFail[0]?.why).toContain("sql/tables.sql leaves that out");
    });

    it.each([
      ["in what it selects", "SUM(units)", "SUM(c.unit)", "unit"],
      ["in how it joins", "ON p.id = c.place", "ON p.id = c.places", "places"]
    ])(
      "fails a view whose own SQL names a column that its table never had, %s",
      async (_, was, now, column) => {
        const SHOPS = "sql/counts.sql";
        const live = {
          [SHOPS]:
            "CREATE TABLE shop.stock_counts AS SELECT item_number, place, units FROM shop.counts",
          [STOCK]: instead(
            "FROM shop.stock_counts",
            "FROM shop.stock_counts c LEFT JOIN places p ON p.id = c.place"
          )
        };
        const { willFail } = await checkOf({ [STOCK]: instead(was, now) }, live);
        expect(asked(willFail).sort()).toEqual([
          "stock_on_hand.item_number",
          "stock_on_hand.units_on_hand"
        ]);
        const files = shopWith(live, { [STOCK]: instead(was, now) });
        expect(willFail[0]).toMatchObject({
          why: `it reads the column \`${column}\`, and no table there has it`,
          file: { path: STOCK, line: lineOf(files, STOCK, now) }
        });
        // One that queries only add rows to can have it.
        const added = instead("CREATE TABLE shop.stock_counts AS", "INSERT INTO shop.stock_counts");
        const some = await checkOf(
          { [STOCK]: instead(was, now) },
          { ...live, [SHOPS]: added(live[SHOPS]) }
        );
        expect(some.willFail).toEqual([]);
      }
    );

    it("says nothing when the view takes the new name, or the table keeps the old column", async () => {
      const follows = {
        ...sales("units AS sold"),
        [SALES]: instead("expr: units\n", "expr: sold\n")
      };
      expect((await checkOf(follows, sales("units"))).willFail).toEqual([]);
      for (const how of [
        "INSERT INTO shop.item_sales",
        CREATE.replace("OR REPLACE TABLE", "TABLE IF NOT EXISTS")
      ]) {
        const { willFail } = await checkOf(sales("units AS sold", how), sales("units", how));
        expect(willFail).toEqual([]);
      }
      // Nobody here knows the columns that a star brings.
      const star = sales("*");
      expect((await checkOf(star, sales("units"))).willFail).toEqual([]);
    });
  });

  it("counts what asks nothing, or cannot be read, and does not guess at it", async () => {
    const unknown = 'ask({ topic: "stock", dimensions: JSON.parse(localStorage.fields) });\n  ';
    const check = await checkOf({
      [APP]: instead("const [items, suppliers", `${unknown}const [items, suppliers`),
      "apps/hours/oxy-app.json": '{ "slug": "hours", "name": "Hours" }',
      "apps/hours/src/main.tsx": "export const hours = [9, 17];"
    });
    expect(check.others).toEqual([{ name: "Hours", slug: "hours", dir: "apps/hours" }]);
    expect(check.partly).toMatchObject([{ path: APP }]);
    expect(check.willFail).toEqual([]);
  });

  it("names the SQL that fills tables and that it does not follow, and no other", async () => {
    const task = (sql: string): string => `tasks:\n  - type: execute_sql\n    ${sql}\n`;
    const INTO = "INTO shop.stock_counts SELECT item_number, place, units FROM shop.counts";
    const FILL = `CREATE OR REPLACE TABLE ${INTO.replace("INTO ", "").replace("SELECT", "AS SELECT")}`;
    const unfollowed = {
      "workflows/a.automation.yml": task(
        "sql_query: CREATE OR REPLACE TABLE {{ schema }}.a AS SELECT 1"
      ),
      "workflows/b.procedure.yml": task("sql_query: |\n      INSERT INTO shop.b SELECT 1"),
      "sql/c.sql": "UPDATE {{ schema }}.item_sales SET units = 0",
      "sql/c1.sql": `${FILL}; ALTER TABLE shop.stock_counts RENAME units TO counted`,
      "sql/c2.sql": `SET TimeZone = 'UTC'; ${FILL}`,
      "sql/c3.sql": `CREATE OR REPLACE TABLE shop.stock_counts (units INT); INSERT ${INTO}`,
      "sql/c4.sql": `${FILL}; INSERT ${INTO.replace("shop.counts", "{{ more }}")}`,
      "sql/c5.sql": `WITH a AS (SELECT 1) UPDATE shop.stock_counts SET units = 0; ${FILL}`,
      "modeling/shop/models/d.sql": "SELECT item_number FROM {{ ref('receipts') }}"
    };
    const others = {
      "sql/e1.sql": `BEGIN; DROP TABLE IF EXISTS shop.stock_counts; ${FILL}; COMMIT; SELECT 1`,
      "sql/e2.sql": `CREATE SCHEMA IF NOT EXISTS shop; DELETE FROM shop.stock_counts; INSERT ${INTO}`,
      "sql/e3.sql": `CREATE TABLE IF NOT EXISTS shop.stock_counts (units INT); INSERT ${INTO}`,
      "sql/e4.sql": `${FILL}; DELETE FROM shop.stock_counts WHERE units = 0`,
      "sql/e5.sql": `${FILL}; WITH a AS (SELECT 1) SELECT * FROM a`,
      "workflows/e.automation.yml": `# insert into, but not here\n${task("sql_file: sql/f.sql")}`,
      "sql/f.sql": "CREATE TABLE shop.item_sales AS SELECT item_number, units FROM shop.receipts",
      "sql/g.sql": "CREATE TABLE shop.g (units INT); SELECT units AS sold FROM shop.g",
      "apps/order-plan/migrations/h.sql": "INSERT INTO notes VALUES ('h')",
      [SALES]: instead("Units sold.", "What was sold.")
    };
    const named = Object.keys(unfollowed);
    expect((await checkOf({ ...unfollowed, ...others })).unfollowed).toEqual(named);
    const gone: Changes = Object.fromEntries(named.map((path) => [path, undefined]));
    expect((await checkOf(gone, unfollowed)).unfollowed).toEqual(named);
    expect((await checkOf({}, unfollowed)).unfollowed).toEqual([]);
  });

  /** The files below a folder of the shop, taken away. */
  const without = (folder: string): Changes => {
    const paths = shopWith().paths();
    return Object.fromEntries(
      paths.filter((path) => path.startsWith(folder)).map((path) => [path, undefined])
    );
  };

  /** Files of the shop with `changes` in it, where `from` is written as `to`. */
  const moved = (from: RegExp, to: string, changes: Changes): Changes => {
    const shop = shopWith(changes);
    const paths = shop.paths().filter((path) => from.test(path));
    return Object.fromEntries(
      paths.flatMap((path) => [
        [path, undefined],
        [path.replace(from, to), shop.read(path)]
      ])
    );
  };

  it("has a new app wait for the first data model, and finds what fails in that one too", async () => {
    const live = { ...without("semantics/"), ...without("apps/order-plan/") };
    const all = Object.fromEntries(Object.keys(live).map((path) => [path, shopWith().read(path)]));
    const wrong = instead("item_sales.units_sold", "item_sales.units_returned");
    const check = await checkOf({ ...all, [APP]: wrong(all[APP] ?? "") }, live);
    expect(check).toMatchObject({ isFirst: true, isEmpty: false, repaired: [], unfilled: [] });
    expect(asked(check.waiting).sort()).toEqual(["order_plan", "stock"]);
    expect(asked(check.willFail)).toEqual(["item_sales.units_returned"]);
  });

  it("fails every app that still asks a data model that is gone", async () => {
    for (const change of [without("semantics/"), { [CONFIG]: undefined }]) {
      const { willFail, isEmpty } = await checkOf(change);
      expect(isEmpty).toBe(true);
      expect(asked(willFail).sort()).toEqual(["order_plan", "sales", "stock"]);
    }
    const none = { [CONFIG]: undefined };
    expect(await checkOf(none, none)).toMatchObject({ isEmpty: true, willFail: [] });
  });
});

describe("what the platform refuses the whole data model for", () => {
  const TOPIC = "semantics/topics/sales.topic.yml";
  const lineIn = (path: string, words: string): number => lineOf(shopWith(), path, words);

  it.each([
    [
      "a formula that points at a view that is not there",
      { [ITEMS]: instead("expr: safety_stock", 'expr: "{{ returns.units }}"') },
      {
        path: ITEMS,
        line: lineIn(ITEMS, "- name: safety_stock"),
        why: "measure `safety_stock` references unknown entity/view `returns` in expr"
      }
    ],
    [
      "a key that is no column of its view",
      { [SALES]: instead("key: item_number", "key: item") },
      {
        path: SALES,
        line: lineIn(SALES, "- name: item\n"),
        why: "entity `item` references key `item` which is not a dimension"
      }
    ],
    [
      "a topic that names a view that is not there",
      { [TOPIC]: instead("  - items", "  - goods") },
      { path: TOPIC, name: "sales", why: "references unknown view: `goods`" }
    ],
    [
      "a settings file with a conflict left in it",
      { [CONFIG]: instead("defaults:", "<<<<<<< HEAD\ndefaults:") },
      { path: CONFIG, line: 7, why: "a merge conflict is left in it" }
    ]
  ])("is %s, said once with those who ask for it", async (_, change, broken) => {
    const check = await checkOf(change);
    expect(check.broken).toMatchObject([{ ...broken, already: false }]);
    expect(check.broken[0]?.at[0]).toMatchObject({ path: APP, app: { name: "Order plan" } });
    expect([check.willFail, check.waiting, check.changed]).toEqual([[], [], []]);
  });

  it("is a word for people that is written in another way than the platform reads it", async () => {
    const wrong = { [SALES]: instead('synonyms: ["sold"]', "synonyms: sold") };
    expect((await checkOf(wrong)).broken).toMatchObject([
      {
        path: SALES,
        name: "item_sales",
        line: lineIn(SALES, "synonyms"),
        why: "`synonyms` of `units_sold` has to be a list of texts",
        already: false
      }
    ]);
    const meta = { [TOPIC]: (text: string) => `${text}meta:\n  owner: the shop\n` };
    expect((await checkOf(meta)).broken).toMatchObject([
      { path: TOPIC, why: "`meta` has to be a list of texts under each of its names" }
    ]);
    // The platform runs with it: there it is read some other way.
    expect((await checkOf({}, wrong)).broken).toEqual([]);
  });

  it("is no number and no `true` for a text of a field: the platform reads it as one", async () => {
    const taken = both(
      instead("    expr: sale_date\n", "    expr: sale_date\n    meta: { since: [2026] }\n"),
      instead(
        "    expr: units\n",
        "    expr: 1\n    samples: [1, 2.5, true]\n    filters:\n      - expr: true\n"
      )
    );
    // A topic that names no view it takes as well.
    const change = { [SALES]: taken, "semantics/topics/new.topic.yml": "name: new\n" };
    expect(await checkOf(change)).toMatchObject({ broken: [], willFail: [] });
    // Of an entity it takes no number either.
    const refused = { [SALES]: instead("key: item_number", "key: 5") };
    expect((await checkOf(refused)).broken).toMatchObject([{ path: SALES, already: false }]);
  });

  describe("though the engine on npm takes it", () => {
    const [KEY, UNITS] = ["    key: item_number\n", "    expr: units\n"];
    const rolled = (measure: string) => (text: string) =>
      `${text}pre_aggregations:\n  - name: by_day\n    measures: [${measure}]\n    time_dimension: item_sales.sale_date\n`;
    const grouped = (group: string) => instead(KEY, `${KEY}    cohorts:\n      alike: ${group}\n`);
    const alike = "{ min_peers: 3, band: { measure: item_sales.net_sales, tolerance: 0.2 } }";
    const said = (more: string) => instead(UNITS, `${UNITS}    ${more}\n`);

    it.each<[string, Changes, string, string]>([
      [
        "a rollup of a number that is gone",
        { [SALES]: rolled("units") },
        "- name: by_day",
        "its rollup `by_day` lists `units`, and it has no such measure"
      ],
      [
        "peers picked by a number that is gone",
        { [ITEMS]: grouped(alike.replace("net_sales", "sales")) },
        "alike:",
        "the group of peers `alike` is picked by `item_sales.sales`, and there is no such field"
      ],
      [
        "peers picked by a number that only another view has",
        { [ITEMS]: grouped(alike.replace("net_sales", "units_on_hand")) },
        "alike:",
        "the group of peers `alike` is picked by `item_sales.units_on_hand`, and there is no such field"
      ],
      [
        "a word that no group of peers has",
        { [ITEMS]: grouped(alike.replace("min_peers", "peers")) },
        "alike:",
        "the group of peers `alike` says `peers`, which is no word for one"
      ],
      [
        "a number compared in a group that is not there",
        { [SALES]: said("default_cohort: item.alikes") },
        "default_cohort:",
        "`units_sold` is compared in `item.alikes`, and there is no such group"
      ],
      [
        "a way to look at a number that it does not know",
        { [SALES]: said("direction: up") },
        "direction:",
        "`direction` of `units_sold` has to be higher_is_better or lower_is_better"
      ]
    ])("is %s", async (_, change, words, why) => {
      const [path = ""] = Object.keys(change);
      const { broken } = await checkOf(change);
      const line = lineOf(shopWith(change), path, words);
      expect(broken).toMatchObject([{ path, line, why, already: false }]);
      // The platform runs with it, so there it is read some other way.
      expect((await checkOf({}, change)).broken).toEqual([]);
    });

    it("is none of these where all of it is there", async () => {
      const sales = both(
        rolled("units_sold, __oxy_row_count"),
        said("default_cohort: item.alike\n    direction: higher_is_better")
      );
      // What was sold of its items can be asked of a supplier, too.
      for (const group of [alike, alike.replace("item_sales", "suppliers")]) {
        const { broken } = await checkOf({ [SALES]: sales, [ITEMS]: grouped(group) });
        expect(broken).toEqual([]);
      }
    });
  });

  describe("in the place of an entity, a dimension or a measure", () => {
    const entry = (list: string) =>
      `an entry of \`${list}\` has no name and no type: a dash too many, or only a word`;
    const DAY = "  - name: sale_date\n    type: date\n    expr: sale_date\n";
    const ITEM = "  - name: item\n    type: foreign\n    key: item_number\n";
    const asMap = (text: string) => `${text.split("measures:")[0]}measures:\n  units_sold: units\n`;

    it.each<[string, (text: string) => string, string, string]>([
      ["a dash too many", instead(DAY, `${DAY}  -\n`), "  -\n", entry("dimensions")],
      ["only a name", instead(DAY, "  - sale_date\n"), "  - sale_date\n", entry("dimensions")],
      ["only the name of an entity", instead(ITEM, "  - item\n"), "  - item\n", entry("entities")],
      ["a dash at the end", (text) => `${text}  -\n`, "  -\n", entry("measures")],
      ["only a number", (text) => `${text}  - 5\n`, "  - 5\n", entry("measures")],
      ["a map, where a list belongs", asMap, "measures:", "`measures` has to be a list"]
    ])(
      "is %s, and no fault of this branch when it is live already",
      async (_, slip, words, why) => {
        const change = { [SALES]: slip };
        const told = {
          path: SALES,
          name: "item_sales",
          why,
          line: lineOf(shopWith(change), SALES, words)
        };
        expect((await checkOf(change)).broken).toMatchObject([{ ...told, already: false }]);
        const other = { [ITEMS]: instead("expr: item_name", "expr: upper(item_name)") };
        const live = await checkOf(other, change);
        expect(live.broken).toMatchObject([{ ...told, already: true }]);
        expect(breaksSomething(live)).toBe(false);
      }
    );
  });

  it.each([
    ["views", "  - item_sales\n  - items\n", " item_sales\n", "views:"],
    ["default_filters", "views:\n", "default_filters:\n  -\nviews:\n", "default_filters:"]
  ])("is a topic whose `%s` it cannot read", async (key, had, has, words) => {
    const change = { [TOPIC]: instead(had, has) };
    const check = await checkOf(change);
    const line = lineOf(shopWith(change), TOPIC, words);
    const why = expect.stringContaining(`it cannot be read: ${key}`);
    expect(check.broken).toMatchObject([{ path: TOPIC, name: "sales", line, why, already: false }]);
    expect(check.willFail).toEqual([]);
  });

  it.each([
    [
      SALES,
      "a tab on an empty line",
      "  - name: net",
      "\t\n  - name: net",
      "a tab starts the line"
    ],
    [TOPIC, "a comment behind a tab", "base_view:", "\t# x\nbase_view:", "a tab starts the line"],
    [TOPIC, "a mark that nobody sees", "name:", "\uFEFFname:", "a byte order mark"],
    [SALES, "a tag", "expr: net", "expr: !net", "it cannot be read: measures[1].expr"]
  ])("is in %s %s, though all of it can be read here", async (path, _, had, has, why) => {
    const change = { [path]: instead(had, has) };
    const line = lineOf(shopWith(change), path, has);
    const told = { path, line, why: expect.stringContaining(why) };
    expect((await checkOf(change)).broken).toMatchObject([{ ...told, already: false }]);
    // What else is wrong is told as well, where the live one has that already.
    const renamed = { [SALES]: instead("- name: units_sold", "- name: sold") };
    const { broken, willFail } = await checkOf(renamed, change);
    expect(broken).toMatchObject([{ ...told, already: true }]);
    expect(asked(willFail)).toEqual(["item_sales.units_sold"]);
  });

  it("is a file that is no YAML, though nobody asks for it", async () => {
    const path = "semantics/views/returns.view.yml";
    const { broken } = await checkOf({ [path]: "name: returns\ndimensions: [\n" });
    expect(broken).toMatchObject([{ path, name: "returns", already: false, at: [] }]);
  });
});
