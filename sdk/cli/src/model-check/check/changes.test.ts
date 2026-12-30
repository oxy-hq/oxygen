import { describe, expect, it } from "vitest";
import { both, type Changes, checkOf, instead, lineOf, shopWith } from "../made-up.js";

const APP = "apps/order-plan/page/main.js";
const STOCK = "semantics/views/stock_on_hand.view.yml";
const SALES = "semantics/views/item_sales.view.yml";
const ITEMS = "semantics/views/items.view.yml";
const CONFIG = "config.yml";

/** The app asks for more. */
const asking = (...questions: object[]) => {
  const first = "const [items, suppliers, sold, stock] = await";
  const more = questions.map((question) => `ask(${JSON.stringify(question)});\n  `).join("");
  return instead(first, more + first);
};

/** The numbers that change together, and what is not the same: `where: was => now`. */
const changedBy = async (change: Changes, live?: Changes) =>
  (await checkOf(change, live)).changed.map(({ fields, why }) => [
    fields.join(", "),
    ...why.map(({ where, was = "", now = "" }) => `${where}: ${was} => ${now}`)
  ]);

const less = { [SALES]: instead("expr: units\n", "expr: units - returned\n") };

const viewOf = (
  name: string,
  from: string,
  measure: string,
  ...by: string[]
): string => `name: ${name}
datasource: corner_shop
${from}
dimensions:
${by.map((each) => `  - { name: ${each}, type: string, expr: ${each} }`).join("\n")}
measures:
  - { name: ${measure}, type: sum, expr: ${measure} }
`;
const topicOf = (name: string): string => `name: ${name}\nviews: [${name}]\n`;

describe("a number that is made another way than before", () => {
  it("is named with the line that says so, and with the places that read it", async () => {
    const { changed } = await checkOf(less);
    const line = lineOf(shopWith(), SALES, "expr: units\n");
    expect(changed).toMatchObject([
      {
        fields: ["item_sales.units_sold"],
        why: [{ where: "units_sold", was: "units", now: "units - returned", path: SALES, line }],
        at: [{ path: APP, app: { name: "Order plan" }, fields: ["item_sales.units_sold"] }],
        runAgain: []
      }
    ]);
  });

  it.each<[string, Changes, string[]]>([
    [
      "a filter",
      {
        [SALES]: instead(
          "expr: units\n",
          "expr: units\n    filters:\n      - expr: NOT is_return\n"
        )
      },
      ["item_sales.units_sold", "units_sold, filters:  => NOT is_return"]
    ],
    [
      "how rows are put together",
      { [ITEMS]: instead("type: average", "type: max") },
      ["items.unit_cost", "unit_cost, type: average => max"]
    ],
    [
      "the rows that the view leaves out, though the warehouse refuses it as it is now",
      {
        [STOCK]: both(
          instead("  GROUP BY", "  WHERE place <> 'window'\n  GROUP BY"),
          instead("  SELECT", "  WITH a AS MATERIALIZED (SELECT 1)\n  SELECT")
        )
      },
      ["stock_on_hand.units_on_hand", "WHERE:  => place <> 'window'"]
    ],
    [
      "the database",
      { [CONFIG]: instead("type: airhouse_managed", "type: duckdb") },
      ["item_sales.units_sold", "database: airhouse_managed => duckdb"]
    ],
    [
      "what else is set of the database, and not what it is: that can be a password",
      {
        [CONFIG]: instead("type: airhouse_managed", "type: airhouse_managed\n    password: secret")
      },
      ["item_sales.units_sold", "database settings: the live ones => others"]
    ]
  ])("shows %s", async (_, change, [field = "", ...why]) => {
    const [[fields, ...said] = [], ...others] = await changedBy(change);
    expect(fields).toContain(field);
    expect([said, others]).toEqual([why, []]);
  });

  it("shows what a topic leaves out, whatever else a place asks through others", async () => {
    const wide = "name: wide\nbase_view: item_sales\nviews: [item_sales]\n";
    const live = {
      "semantics/topics/wide.topic.yml": wide,
      [APP]: instead('topic: "sales"', 'topic: window.wide ? "sales" : "wide"')
    };
    const filter = "default_filters:\n  - { field: item_sales.units_sold, gt: { value: 0 } }\n";
    const change = { "semantics/topics/sales.topic.yml": (text: string) => text + filter };
    expect(await changedBy(change, live)).toEqual([
      ["item_sales.units_sold", "topic filter:  => item_sales.units_sold gt 0"]
    ]);
  });

  describe("shows how its view is joined to others", () => {
    const SUPPLIERS = "semantics/views/suppliers.view.yml";
    const dimensions = ["suppliers.supplier_name"];
    const measures = ["item_sales.units_sold"];
    const live = {
      // From what was sold to who supplies it, by way of the items.
      [APP]: asking({ topic: "sales", dimensions, measures }),
      [ITEMS]: instead("dimensions:\n", "dimensions:\n  - { name: old, type: string, expr: old }\n")
    };
    const KEY = "expr: supplier_id\n";

    it.each<[string, Changes, string]>([
      [
        "by another key",
        { [ITEMS]: instead("key: supplier_id", "key: old") },
        "joined by: items, primary item by item_number, foreign supplier by supplier_id => items, primary item by item_number, foreign supplier by old"
      ],
      [
        "by a key that is made another way",
        { [SUPPLIERS]: instead(KEY, "expr: lower(supplier_id)\n") },
        "supplier_id: supplier_id => lower(supplier_id)"
      ],
      [
        "by way of a view that nobody names",
        { [ITEMS]: instead("table: shop.items", "table: shop.items_2") },
        "FROM: shop.items => shop.items_2"
      ],
      [
        "to one that is taken for its own now",
        { [SALES]: instead("type: foreign", "type: primary") },
        "joined by: item_sales, foreign item by item_number => item_sales, primary item by item_number"
      ]
    ])("%s", async (_, change, why) => {
      const { changed } = await checkOf(change, live);
      const told = changed.filter(({ fields }) => fields.includes("item_sales.units_sold"));
      const whys = told.flatMap(({ why: all }) =>
        all.map(({ where, was = "", now = "" }) => `${where}: ${was} => ${now}`)
      );
      expect(whys).toContain(why);
    });

    it("not when one of the two versions refuses the question", async () => {
      const again = "measures:\n  - { name: again, type: sum, expr: units }\n";
      const ask = { topic: "sales", dimensions, measures: [...measures, "item_sales.again"] };
      const change = { [SALES]: instead("measures:\n", again), [APP]: asking(ask) };
      const { waiting, changed } = await checkOf(change, live);
      expect(waiting).toMatchObject([{ asked: ["item_sales.again"] }]);
      expect(changed).toEqual([]);
    });

    it("only where the platform joins it", async () => {
      const alone = {
        ...live,
        [APP]: asking({ topic: "order_plan", measures: ["suppliers.lead_time_days"] })
      };
      const change = { [ITEMS]: instead("key: supplier_id", "key: old") };
      expect(await changedBy(change, alone)).toEqual([]);
      // Its topic starts from another view now, and the platform still reads no more than the one.
      const start = instead("base_view: items", "base_view: suppliers");
      const topic = { "semantics/topics/order_plan.topic.yml": start };
      expect(await changedBy(topic, alone)).toEqual([]);
    });
  });

  it("shows what is not the same in a field that its topic leaves something out by", async () => {
    const TOPIC = "semantics/topics/sales.topic.yml";
    const filter = "default_filters:\n  - { field: items.is_discontinued, eq: { value: false } }\n";
    const change = { [ITEMS]: instead("expr: is_discontinued", "expr: NOT is_bought") };
    const [told] = (await checkOf(change, { [TOPIC]: (text) => text + filter })).changed;
    expect(told).toMatchObject({
      fields: ["items.is_discontinued", "item_sales.units_sold"],
      why: [{ where: "is_discontinued", was: "is_discontinued", now: "NOT is_bought", path: ITEMS }]
    });
  });

  it("shows who else each item is compared with, which moves how it stands beside them", async () => {
    const group = (least: number) =>
      instead(
        "    key: item_number\n",
        `    key: item_number\n    cohorts:\n      all: { min_peers: ${least} }\n`
      );
    const question = {
      entity: "item",
      measure: "item_sales.units_sold",
      time_dimension: "item_sales.sale_date",
      cohort: "item.all"
    };
    const ask = `window.oxy.peerCohort.resolve(${JSON.stringify(question)});\n`;
    const live = { [APP]: (text: string) => text + ask, [ITEMS]: group(3) };
    expect(
      await changedBy({ [ITEMS]: () => group(5)(shopWith().read(ITEMS) ?? "") }, live)
    ).toEqual([["item_sales.units_sold", 'peers: {"min_peers":3} => {"min_peers":5}']]);
  });

  it("is not one of which only the words for people changed, or how to look at it", async () => {
    const words = "What we have.\n    direction: lower_is_better";
    const { changed, files } = await checkOf({
      [STOCK]: instead("Units the shop has now.", words)
    });
    expect([files.views, changed]).toEqual([[STOCK], []]);
  });

  it("is not one that no app reads, that is new, or that can no longer be worked out", async () => {
    const unread = { [SALES]: instead("expr: net_sales", "expr: net_sales - tax") };
    expect(await changedBy(unread)).toEqual([]);
    const isNew = {
      [SALES]: instead("name: units_sold", "name: sold"),
      [APP]: instead("item_sales.units_sold", "item_sales.sold"),
      [CONFIG]: instead("type: airhouse_managed", "type: duckdb")
    };
    expect((await changedBy(isNew)).join()).not.toContain("item_sales.sold");
    const nowhere = { [SALES]: instead("datasource: corner_shop", "datasource: old_shop") };
    expect(await changedBy(nowhere)).toEqual([]);
  });
});

describe("a table that the workspace's own SQL fills", () => {
  const MARGIN = "sql/z_item_margin.sql";
  const RANK = "sql/item_rank.sql";
  const VIEW = "semantics/views/item_margin.view.yml";
  const ofTable = (name: string, measure: string): string =>
    viewOf(name, `table: gold.${name}`, measure, "item_number");
  const question = (topic: string, measure: string) => ({
    topic,
    dimensions: [`${topic}.item_number`],
    measures: [`${topic}.${measure}`]
  });

  /** Two tables, the second one from the first. */
  const GOLD: Changes = {
    [MARGIN]: `CREATE OR REPLACE TABLE gold.item_margin AS
SELECT s.item_number, SUM(s.net_sales) - SUM(s.cost) AS margin, SUM(s.freight) AS freight
FROM shop.item_sales s
GROUP BY s.item_number;
`,
    [RANK]:
      "CREATE TABLE gold.item_rank AS SELECT item_number, freight AS place FROM gold.item_margin;",
    [VIEW]: ofTable("item_margin", "margin"),
    "semantics/views/item_rank.view.yml": ofTable("item_rank", "place"),
    "semantics/topics/item_margin.topic.yml": topicOf("item_margin"),
    "semantics/topics/item_rank.topic.yml": topicOf("item_rank"),
    [APP]: asking(question("item_margin", "margin"), question("item_rank", "place"))
  };

  it("changes the numbers of its view once it has run, and those of a table from it then", async () => {
    const of = async (from: string, to: string) => checkOf({ [MARGIN]: instead(from, to) }, GOLD);
    const { changed, files } = await of("SUM(s.cost)", "SUM(s.cost + s.freight)");
    expect(files.sql).toEqual([MARGIN]);
    expect(changed).toMatchObject([
      { fields: ["item_margin.margin"], why: [{ path: MARGIN, line: 2 }], runAgain: [MARGIN] }
    ]);
    expect((await of("SUM(s.freight)", "SUM(s.freight) / 100")).changed).toMatchObject([
      { fields: ["item_rank.place"], why: [{ where: "freight" }], runAgain: [MARGIN, RANK] }
    ]);
  });

  it("names every new file that has to run, each behind those that fill what it reads", async () => {
    const BILLS = "sql/zz_bills.sql";
    const change = {
      [BILLS]: "CREATE TABLE gold.bills AS SELECT sum(freight) AS freight FROM shop.bills;",
      [MARGIN]: both(
        instead("SUM(s.cost)", "SUM(s.price)"),
        instead("SUM(s.freight)", "(SELECT freight FROM gold.bills)")
      )
    };
    const { changed } = await checkOf(change, { ...GOLD, [RANK]: undefined });
    expect(changed).toMatchObject([{ fields: ["item_margin.margin"], runAgain: [BILLS, MARGIN] }]);
  });

  it("keeps a question waiting that takes a column from it which is not there yet", async () => {
    const filled = String(GOLD[MARGIN]).replace("AS margin", "AS margin, 1 AS last_day");
    const change = { [MARGIN]: filled.replace("1 AS", "MAX(s.day) AS") };
    const sql = "sql: SELECT *, last_day - 1 AS a FROM gold.item_margin";
    const inSql = { ...change, [VIEW]: instead("table: gold.item_margin", sql) };
    const inField = { ...change, [VIEW]: instead("expr: margin", "expr: margin * last_day") };
    const unfilled = [{ asked: ["item_margin"], runFirst: [MARGIN] }];
    expect(await checkOf(inSql, GOLD)).toMatchObject({ unfilled, changed: [], willFail: [] });
    expect(await checkOf(inField, GOLD)).toMatchObject({ unfilled, willFail: [] });
    // A view that only names its table is asked for the fields of a question, and no more.
    expect((await checkOf(change, GOLD)).unfilled).toEqual([]);
    // It is there already, or somebody else may fill it.
    for (const before of [filled, undefined]) {
      expect((await checkOf(inField, { ...GOLD, [MARGIN]: before })).unfilled).toEqual([]);
    }
  });

  it("is not told of for a change that is in the view, and does not have to run", async () => {
    const less = { [VIEW]: instead("expr: margin", "expr: margin - freight") };
    expect(await changedBy(less, GOLD)).toEqual([
      ["item_margin.margin", "margin: margin => margin - freight"]
    ]);
    const change = {
      [VIEW]: instead("expr: margin", "expr: margin * 2"),
      [MARGIN]: instead("SUM(s.freight)", "MAX(s.freight)")
    };
    const { changed } = await checkOf(change, { ...GOLD, [RANK]: undefined });
    expect(changed).toMatchObject([{ fields: ["item_margin.margin"], runAgain: [] }]);
  });

  it("is told by the file that changed where several fill one table", async () => {
    const OLD = "sql/old_margin.sql";
    const more = "INSERT INTO gold.item_margin SELECT item_number, net AS margin, 0 FROM shop.old;";
    // What has something to fill in is made into SQL first.
    const TEMPLATE = "sql/old_margin.template.sql";
    const less = instead("net AS", "net - cost AS");
    const live = { ...GOLD, [OLD]: more, [TEMPLATE]: more.replace("0", "{{ freight }}") };
    const { changed } = await checkOf({ [OLD]: less, [TEMPLATE]: less }, live);
    const why = [{ where: "margin", was: "net", now: "net - cost", path: OLD, line: 1 }];
    expect(changed).toMatchObject([{ why, runAgain: [OLD] }]);
  });

  it("is told of what is done to its rows once they are in it", async () => {
    const then = (statement: string) => ({ [MARGIN]: (text: string) => `${text}${statement};\n` });
    const only = { ...GOLD, [RANK]: undefined };
    const late = "DELETE FROM gold.item_margin WHERE margin < 0";
    expect(await changedBy(then(late), only)).toEqual([
      ["item_margin.margin", `DELETE:  => ${late}`]
    ]);
    // One that takes out all of them makes room for those that follow.
    const { changed } = await checkOf(
      { [MARGIN]: (text) => `DELETE FROM gold.item_margin;\n${text}` },
      only
    );
    expect(changed).toEqual([]);
  });

  it("takes the columns of an INSERT by their place", async () => {
    const only = { ...GOLD, [RANK]: undefined };
    const into = (columns: string) => ({
      [MARGIN]: instead(
        "CREATE OR REPLACE TABLE gold.item_margin AS",
        `INSERT INTO gold.item_margin (${columns})`
      )
    });
    expect(await changedBy(into("item_number, margin, freight"), only)).toEqual([]);
    const [turned] = await changedBy(into("item_number, freight, margin"), only);
    expect(turned?.[0]).toBe("item_margin.margin");
  });

  it("is taken for a plain table where it is filled from itself", async () => {
    const log = "INSERT INTO gold.item_margin SELECT * FROM gold.item_margin WHERE margin > 0;";
    const check = await checkOf({ [MARGIN]: `${log}\n` }, { ...GOLD, [MARGIN]: log });
    expect(check).toMatchObject({ willFail: [], changed: [] });
  });

  it("can be joined to one that nothing is taken from: that is said, for nobody proves it", async () => {
    const join = "LEFT JOIN shop.crates c ON c.item_number = s.item_number\nGROUP BY";
    const { changed, onTrust } = await checkOf({ [MARGIN]: instead("GROUP BY", join) }, GOLD);
    expect(changed).toEqual([]);
    expect(onTrust).toEqual([{ name: "c", path: MARGIN, line: 4, isGone: false }]);
    const crates = { ...GOLD, [MARGIN]: instead("GROUP BY", join)(String(GOLD[MARGIN])) };
    const without = await checkOf({ [MARGIN]: instead(join, "GROUP BY") }, crates);
    expect(without.onTrust).toMatchObject([{ name: "c", isGone: true }]);
    const other = await checkOf({ [MARGIN]: instead("c.item_number", "c.item") }, crates);
    expect(other.onTrust).toMatchObject([{ name: "c", isGone: false }]);
  });
});

describe("a view that puts several queries together", () => {
  const SHARE = "  - { name: share, type: number, expr: SUM(lines) / SUM(SUM(lines)) OVER () }\n";
  /** One for each source, which reads the table of that name, or another one. */
  const queries = (sources: string[], tables = sources): string => {
    const ofOne = (source: string, at: number): string =>
      `SELECT '${source}' AS source, day, SUM(n) AS lines FROM shop.${tables[at]} GROUP BY 1, 2`;
    return sources.map(ofOne).join(" UNION ALL ");
  };
  const loads = (sql: string, ...by: string[]): Changes => ({
    "semantics/views/loads.view.yml": viewOf("loads", `sql: ${sql}`, "lines", "day", ...by) + SHARE
  });
  /** A question that is split by one of its columns. */
  const splitBy = (column: string, ...measures: string[]): Changes => ({
    "semantics/topics/loads.topic.yml": topicOf("loads"),
    [APP]: asking({ topic: "loads", dimensions: [column], measures })
  });
  const before = queries(["sales", "stock"]);

  it.each([
    ["sales", "stock", "returns"],
    ["sales", "returns", "stock"],
    ["returns", "sales", "stock"]
  ])("has one more line for one that is split by their names: %s, %s, %s", async (...sources) => {
    const now = loads(queries(sources), "source");
    const ofBoth = ["loads.lines", "loads.share"];
    const live = { ...loads(before, "source"), ...splitBy("loads.source", ...ofBoth) };
    const came = ["FROM:  => shop.returns", "source:  => 'returns'"];
    // But each of them has another share of all.
    expect(await changedBy(now, live)).toEqual([["loads.share", ...came]]);
    const byDay = { ...live, ...splitBy("loads.day", ...ofBoth) };
    expect(await changedBy(now, byDay)).toEqual([[ofBoth.join(", "), ...came]]);
    // It is the same with a query around them that passes them on, whatever fills their tables.
    const passed = (all: string): Changes => ({
      ...loads(`SELECT * FROM (${all})`, "source"),
      "sql/returns.sql": "CREATE TABLE shop.returns AS SELECT day, n FROM shop.bills WHERE n < 0;"
    });
    const all = await changedBy(passed(queries(sources)), { ...live, ...passed(before) });
    expect(all.map(([fields]) => fields)).toEqual(["loads.share"]);
    // Two that read each other's table now: that is told, and nobody can show it.
    const tables = sources.map((each) => ({ sales: "stock", stock: "sales" })[each] ?? each);
    const swapped = loads(queries(sources, tables), "source");
    expect(await changedBy(swapped, live)).toContainEqual(["loads.lines"]);
  });

  it.each([
    [
      "each with their sum",
      "SELECT source, day, lines / (SELECT SUM(lines) FROM l) AS lines FROM l"
    ],
    [
      "all in one line more",
      "SELECT * FROM l UNION ALL SELECT 'all', day, SUM(lines) FROM l GROUP BY 1, 2"
    ],
    ["to keep the first ones", "SELECT * FROM l", "LIMIT 2"],
    ["to leave those out", "SELECT * FROM l", "OFFSET 2"]
  ])("can hold their rows against each other: %s", async (_, around, behind = "") => {
    const put = (all: string): Changes => loads(`WITH l AS (${all} ${behind}) ${around}`, "source");
    const live = { ...put(before), ...splitBy("loads.source", "loads.lines") };
    const [changed] = await changedBy(put(queries(["sales", "returns", "stock"])), live);
    expect(changed).toContain("FROM:  => shop.returns");
  });

  it("moves nothing when it says at last which of them a row is from, or calls one another name", async () => {
    const app = splitBy("loads.source", "loads.lines");
    expect(await changedBy(loads(before, "source"), { ...loads(before), ...app })).toEqual([]);
    const renamed = loads(before.replace("'stock'", "'shelf'"), "source");
    expect(await changedBy(renamed, { ...loads(before, "source"), ...app })).toEqual([
      ["loads.lines", "source: 'stock' => 'shelf'"]
    ]);
  });
});
