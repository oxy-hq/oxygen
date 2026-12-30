import { describe, expect, it } from "vitest";
import type { Question } from "../asks/question.js";
import { both, type Changes, instead, lineOf, shopWith, theEngine } from "../made-up.js";
import { type DataModel, modelsIn } from "./data-model.js";
import { Definitions } from "./definitions.js";
import { type Fault, faultsOf } from "./faults.js";

const SALES = "semantics/views/item_sales.view.yml";
const ITEMS = "semantics/views/items.view.yml";
const STOCK = "semantics/views/stock_on_hand.view.yml";
const TOPIC = "semantics/topics/sales.topic.yml";

async function faultsIn(asked: Partial<Question>, changes: Changes = {}): Promise<Fault[]> {
  const files = shopWith(changes);
  const [model] = modelsIn(files) as [DataModel];
  const nothing = { topic: "sales", dimensions: [], measures: [], times: [], filters: [] };
  const definitions = new Definitions(model, files, []);
  return faultsOf({ ...nothing, ...asked }, { engine: await theEngine(), model, definitions });
}

const sold = { measures: ["item_sales.units_sold"] };

describe("what is wrong with a question", () => {
  it("is each field that is not there, wherever the question names it", async () => {
    const faults = await faultsIn({
      dimensions: ["item_sales.item"],
      measures: ["item_sales.units"],
      times: [{ dimension: "item_sales.sale_day" }],
      filters: [
        { field: "item_sales.store", op: "eq" },
        { field: "item_sales.units_sold", op: "gt" }
      ]
    });
    expect(faults.map(({ asked, meant }) => [asked, meant])).toEqual([
      ["item_sales.item", "item_sales.item_number"],
      ["item_sales.units", "item_sales.units_sold"],
      ["item_sales.sale_day", "item_sales.sale_date"],
      ["item_sales.store", undefined]
    ]);
  });

  it("is a number that is asked for as a column, or the other way round", async () => {
    const turned = { dimensions: sold.measures, measures: ["item_sales.item_number"] };
    expect((await faultsIn(turned)).map(({ why }) => why)).toEqual([
      "it is a measure, asked for as a dimension",
      "it is a dimension, asked for as a measure"
    ]);
  });

  it("is a view that the field does not name, and that the platform does not look for", async () => {
    const why = "the view is not named with it";
    const filters = [{ field: "sale_date", op: "in_date_range" }];
    expect(await faultsIn({ measures: ["units_sold"], filters })).toEqual([
      { about: "field", asked: "units_sold", why, meant: "item_sales.units_sold" },
      { about: "field", asked: "sale_date", why, meant: "item_sales.sale_date" }
    ]);
    // A topic that has the name of its view finds a filter there.
    const path = "semantics/topics/item_sales.topic.yml";
    const same = { [path]: "name: item_sales\nviews: [item_sales]\n" };
    expect(await faultsIn({ ...sold, topic: "item_sales", filters }, same)).toEqual([]);
  });

  it("is said of a view once, with the one of the topic that has all of it", async () => {
    const asked = { dimensions: ["old_sales.item_number"], measures: ["old_sales.units_sold"] };
    expect(await faultsIn(asked)).toEqual([
      { about: "view", asked: "old_sales", why: "there is no such view", meant: "item_sales" }
    ]);
  });
});

describe("what is wrong with a comparison of each item with its peers", () => {
  const peers = { entity: "item", group: "same_shelf" };
  const filters = [{ field: "item_sales.sale_date", op: "in_date_range" }];
  const compared = { topic: "", filters, peers };
  const cohorts = "    key: item_number\n    cohorts:\n      same_shelf: { min_peers: 3 }\n";
  const grouped = { [ITEMS]: instead("    key: item_number\n", cohorts) };

  it("is a field that is not there, as with any other question", async () => {
    expect(await faultsIn({ ...sold, ...compared }, grouped)).toEqual([]);
    const measures = ["item_sales.units"];
    expect(await faultsIn({ ...compared, measures }, grouped)).toMatchObject([
      { about: "field", asked: "item_sales.units", meant: "item_sales.units_sold" }
    ]);
    expect(await faultsIn({ ...compared, measures: ["sales.units"] }, grouped)).toMatchObject([
      { about: "view", asked: "sales", why: "there is no such view" }
    ]);
  });

  it("is a kind of thing or a group of peers that the data model does not have", async () => {
    const asking = (more: Partial<typeof peers>) => ({
      ...sold,
      ...compared,
      peers: { ...peers, ...more }
    });
    const why = "`item` has no such group";
    expect(await faultsIn(asking({ group: "same_shelfs" }), grouped)).toEqual([
      { about: "group of peers", asked: "same_shelfs", why, meant: "same_shelf" }
    ]);
    expect(await faultsIn(asking({ entity: "items" }), grouped)).toMatchObject([
      { about: "entity", asked: "items", meant: "item" }
    ]);
    // The usual group of a number is the one that its view names.
    const usual = asking({ group: undefined });
    const [fault] = await faultsIn(usual, grouped);
    expect(fault?.why).toBe("it has no usual group of peers, and the app names none");
    const named = instead(
      "    expr: units\n",
      "    expr: units\n    default_cohort: item.same_shelf\n"
    );
    expect(await faultsIn(usual, { ...grouped, [SALES]: named })).toEqual([]);
  });
});

describe("what is wrong in the data model behind a question", () => {
  it("is told of the topic, in the first words of the engine", async () => {
    const filter = "default_filters:\n  - field: item_sales.gone\n    eq: { value: 1 }\n";
    const faults = await faultsIn(sold, { [TOPIC]: (text) => text + filter });
    const why = expect.stringContaining("item_sales.gone");
    expect(faults).toEqual([{ about: "topic", asked: "sales", why, file: { path: TOPIC } }]);
  });

  it("is an order by what the question does not ask for", async () => {
    expect(await faultsIn({ ...sold, sorted: sold.measures })).toEqual([]);
    const why = expect.stringMatching(/order field .*item_sales\.net_sales.* not projected/);
    expect(await faultsIn({ ...sold, sorted: ["item_sales.net_sales"] })).toMatchObject([{ why }]);
  });

  it("is a database that the workspace does not declare", async () => {
    const renamed = { "config.yml": instead("name: corner_shop", "name: corner_shops") };
    expect(await faultsIn(sold, renamed)).toEqual([
      {
        about: "database",
        asked: "corner_shop",
        why: "config.yml has no such database",
        file: { path: SALES, line: 3 }
      }
    ]);
  });

  const stock = { topic: "stock", measures: ["stock_on_hand.units_on_hand"] };

  it("is a column that the view's own SQL does not give", async () => {
    const less = { [STOCK]: instead("AS units_on_hand", "AS units") };
    const line = lineOf(shopWith(), STOCK, "- name: units_on_hand");
    expect(await faultsIn(stock, less)).toEqual([
      {
        about: "field",
        asked: "stock_on_hand.units_on_hand",
        why: "the SQL behind it has no column `units_on_hand`",
        file: { path: STOCK, line }
      }
    ]);
    // Of a table that is filled elsewhere nobody here knows the columns.
    const columns = "SELECT item_number, place, SUM(units) AS units_on_hand";
    expect(await faultsIn(stock, { [STOCK]: instead(columns, "SELECT *") })).toEqual([]);
  });

  it("is a formula that adds up what it has added up itself", async () => {
    const expr = (formula: string): Changes => ({
      [SALES]: instead("expr: units\n", `expr: ${formula}\n`)
    });
    const why = "its formula adds up all rows itself, and `type: sum` cannot do that again";
    const line = lineOf(shopWith(), SALES, "expr: units\n");
    expect(await faultsIn(sold, expr("sum(units)"))).toEqual([
      { about: "field", asked: "item_sales.units_sold", why, file: { path: SALES, line } }
    ]);
    // A query in brackets adds up rows of its own, and `type: number` leaves all of it to the formula.
    const own = "units / (SELECT sum(units) FROM shop.item_sales)";
    expect(await faultsIn(sold, expr(own))).toEqual([]);
    const number = both(
      expr("sum(units)")[SALES] as (text: string) => string,
      instead("type: sum", "type: number")
    );
    expect(await faultsIn(sold, { [SALES]: number })).toEqual([]);
  });

  it("is a bracket without its other half, in a formula or in the SQL of the view", async () => {
    const why = "a bracket in its SQL has no other half";
    const formula = { [SALES]: instead("expr: units\n", "expr: coalesce(units, 0\n") };
    expect(await faultsIn(sold, formula)).toMatchObject([{ asked: "item_sales.units_sold", why }]);
    const change = { [STOCK]: instead("SUM(units)", "SUM(units") };
    const line = lineOf(shopWith(change), STOCK, "SUM(units");
    expect(await faultsIn(stock, change)).toMatchObject([
      { about: "view", asked: "stock_on_hand", why, file: { path: STOCK, line } }
    ]);
  });

  it("is a query that Airhouse refuses to those who may only read", async () => {
    const named = "  WITH counts AS MATERIALIZED (SELECT * FROM shop.stock_counts)\n  SELECT item";
    const change = { [STOCK]: instead("  SELECT item", named) };
    const [fault] = await faultsIn(stock, change);
    const line = lineOf(shopWith(), STOCK, "  SELECT item");
    expect(fault).toMatchObject({ about: "view", file: { path: STOCK, line } });
    expect(fault?.why).toContain("AS MATERIALIZED");
    // The rule is Airhouse's: no other database has it.
    const other = { ...change, "config.yml": instead("airhouse_managed", "postgres") };
    expect(await faultsIn(stock, other)).toEqual([]);
  });
});
