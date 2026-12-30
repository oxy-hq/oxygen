import { describe, expect, it } from "vitest";
import { type Changes, filesFrom, instead, shopWith } from "../made-up.js";
import { askedThrough, type DataModel, modelNear, modelsIn } from "./data-model.js";

const ITEMS = "semantics/views/items.view.yml";
const PLAN = "semantics/topics/order_plan.topic.yml";
const SALES = "semantics/views/item_sales.view.yml";
const SUPPLIERS = "semantics/views/suppliers.view.yml";

const modelOf = (changes: Changes = {}): DataModel => modelsIn(shopWith(changes))[0] as DataModel;

describe("a workspace's data model", () => {
  it("has the views, the topics and the databases that its files say", () => {
    const { views, topics, databases, broken } = modelOf();
    expect([...views.keys()]).toEqual(["item_sales", "items", "stock_on_hand", "suppliers"]);
    expect(topics.get("order_plan")).toMatchObject({ baseView: "items" });
    expect(views.get("items")?.entities).toMatchObject([
      { name: "item", primary: true, keys: ["item_number"] },
      { name: "supplier", primary: false, keys: ["supplier_id"] }
    ]);
    // The platform's own warehouse speaks DuckDB.
    expect([...databases.values()]).toMatchObject([{ name: "corner_shop", dialect: "duckdb" }]);
    expect(broken).toEqual([]);
  });

  it("asks a topic in the database of its first view, by the names of their files", () => {
    const model = modelOf({
      [PLAN]: (text) => text.replace("  - items\n", "").replace("  - suppliers\n", "$&  - items\n"),
      [ITEMS]: instead("datasource: corner_shop", "datasource: old_shop")
    });
    const topic = model.topics.get("order_plan");
    expect(topic?.views).toEqual(["suppliers", "items"]);
    expect(topic && askedThrough(model, topic)?.datasource).toBe("old_shop");
  });

  it("takes the spellings that the platform takes, and gives the engine its own", () => {
    const spelled = (text: string): string =>
      text.replace("datasource:", "data_source:").replace("type: average", "type: avg");
    const suppliers = modelOf({ [SUPPLIERS]: spelled }).views.get("suppliers");
    const text = suppliers?.text ?? "";
    expect(suppliers?.measures.get("lead_time_days")?.type).toBe("average");
    expect(JSON.parse(text)).toMatchObject({ datasource: "corner_shop" });
    expect(JSON.parse(text).measures.at(-1)).toEqual({ name: "__oxy_row_count", type: "count" });
  });

  it("has only what the platform compiles, and the first of two measures with one name", () => {
    const { views } = modelOf({
      "semantics/a.view.yaml": "name: a\n",
      "semantics/b.test.view.yml": "name: b\n",
      [SALES]: instead("measures:\n", "measures:\n  - name: units_sold\n    expr: net_sales\n")
    });
    expect([...views.keys()]).toEqual(["item_sales", "items", "stock_on_hand", "suppliers"]);
    expect(views.get("item_sales")?.measures.get("units_sold")?.written.expr).toBe("net_sales");
    expect(modelsIn(shopWith({ "config.yml": undefined, "config.yaml": "" }))).toEqual([]);
  });

  it("reads the rest when one file cannot be read, or has the name of another", () => {
    const twin = "semantics/views/a_twin.view.yml";
    const { views, broken } = modelOf({
      [twin]: "name: items\ndatasource: corner_shop\ntable: shop.old_items\n",
      [SUPPLIERS]: instead("dimensions:", "dimensions: ["),
      [PLAN]: "name: order_plan\nviews: *not_in_the_file\n",
      // The platform does not look there either.
      "dist/semantics/views/old.view.yml": "name: old\n"
    });
    expect([...views.keys()]).toEqual(["items", "item_sales", "stock_on_hand"]);
    expect(broken.map(({ path }) => path)).toEqual([PLAN, ITEMS, SUPPLIERS]);
    expect(broken[1]?.why).toBe(`\`items\` is already the name of ${twin}`);
    expect(broken[2]?.line).toBeGreaterThan(1);
  });
});

describe("the data model that an app reads", () => {
  it("is that of the folder it lies in, or of the workspace beside it", () => {
    const workspace = (dir: string) => ({
      [`${dir}config.yml`]: "databases: []\n",
      [`${dir}semantics/views/a.view.yml`]: "name: a\n"
    });
    const models = modelsIn(
      filesFrom({ ...workspace(""), ...workspace("shops/north/"), "shops/config.yml": "" })
    );
    expect(models.map(({ dir }) => dir)).toEqual([".", "shops/north"]);
    const near = (app: string) => modelNear(models, app)?.dir;
    expect(["apps/plan", "shops/north/apps/plan", "shops/apps/plan"].map(near)).toEqual([
      ".",
      "shops/north",
      "shops/north"
    ]);
  });
});
