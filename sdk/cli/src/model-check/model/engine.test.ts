import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import type { Question } from "../asks/question.js";
import { type Changes, instead, shopWith, theEngine } from "../made-up.js";
import { type DataModel, modelsIn } from "./data-model.js";

/** What the engine answers: the SQL on one line, or why not. */
async function answerTo(asked: Partial<Question>, changes: Changes = {}): Promise<string> {
  const [model] = modelsIn(shopWith(changes)) as [DataModel];
  const nothing = { topic: "sales", dimensions: [], measures: [], times: [], filters: [] };
  const answer = (await theEngine()).ask(model, { ...nothing, ...asked });
  return "refused" in answer ? answer.refused : answer.sql.replace(/\s+/g, " ").toLowerCase();
}

const TOPIC = "semantics/topics/sales.topic.yml";
const sold = { measures: ["item_sales.units_sold"] };

describe("a question put to the platform's engine", () => {
  it("is answered with the warehouse's SQL, and with what its topic leaves out", async () => {
    const asked = {
      ...sold,
      dimensions: ["item_sales.item_number"],
      filters: [{ field: "item_sales.sale_date", op: "in_date_range" }]
    };
    const sql = await answerTo(asked);
    expect(sql).toMatch(/sum\(.*units.*\).* from shop\.item_sales.* where .*sale_date/);
    const filter = "default_filters:\n  - field: item_sales.item_number\n    neq: { value: X }\n";
    expect(await answerTo(sold)).not.toContain("where");
    expect(await answerTo(sold, { [TOPIC]: (text) => text + filter })).toMatch(
      /where .*item_number/
    );
  }, 20_000);

  it("is answered whatever kind of database the workspace has", async () => {
    const url = new URL("../../../json-schemas/config.json", import.meta.url);
    for (const { properties } of JSON.parse(readFileSync(url, "utf8")).definitions.Database.oneOf) {
      const config = { "config.yml": instead("airhouse_managed", properties.type.enum[0]) };
      expect(await answerTo(sold, config)).toMatch(/^with|^select/);
    }
  });

  it("is refused when it takes from two databases, for a topic is asked in one", async () => {
    const asked = { ...sold, dimensions: ["suppliers.supplier_name"] };
    const moved = (kind: string) => ({
      "config.yml": instead("defaults:", `  - name: old_shop\n    type: ${kind}\n\ndefaults:`),
      "semantics/views/suppliers.view.yml": instead("corner_shop", "old_shop")
    });
    const why = "`suppliers` is in the database `old_shop`";
    expect(await answerTo(asked, moved("postgres"))).toContain(why);
    expect(await answerTo(asked, moved("duckdb\n    dataset: old"))).toContain(why);
    // Two names can stand for one database.
    expect(await answerTo(asked, moved("airhouse_managed"))).toMatch(/join .*suppliers/);
  });

  it("is given every view that it can touch: also one that lies between those it names", async () => {
    const asked = { ...sold, dimensions: ["suppliers.supplier_name"] };
    expect(await answerTo(asked)).toMatch(/join .*shop\.items/);
    // A formula can name a view that the question does not.
    const other = {
      "semantics/views/item_sales.view.yml": (text: string) =>
        text.replace("expr: units\n", 'expr: "units * {{ items.unit_cost }}"\n')
    };
    expect(await answerTo(sold, other)).toMatch(/join .*shop\.items/);
  });

  it("is refused where the platform refuses it", async () => {
    expect(await answerTo({ topic: "nothing" })).toMatch(/'nothing' not found/);
    const times = [{ dimension: "item_sales.sale_date", granularity: "fortnight" }];
    expect(await answerTo({ times })).toMatch(/no granularity `fortnight`/);
    const nowhere = { [TOPIC]: "name: sales\nviews: [nowhere]\n" };
    expect(await answerTo(sold, nowhere)).toMatch(/no datasource/i);
  });
});
