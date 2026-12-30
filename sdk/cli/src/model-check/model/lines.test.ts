import { describe, expect, it } from "vitest";
import { linesOf } from "./lines.js";

const FILE = `# What was sold.
name: sales
sql: |
  SELECT day,
         units
  FROM shop.sales
measures:
  - name: units
    expr: units
  - name: money
    expr: "price * units"
`;

describe("the line of a file that something is on", () => {
  const lines = linesOf(FILE);

  it("follows the keys and the names of a list", () => {
    expect(lines.at("name")).toBe(2);
    expect(lines.at("measures", { named: "money" })).toBe(10);
    expect(lines.at("measures", 1)).toBe(10);
    expect(lines.at("measures", { named: "money" }, "expr")).toBe(11);
  });

  it("is that of the last step that is there", () => {
    expect(lines.at("measures", { named: "units" }, "filters")).toBe(8);
    expect(lines.at("nothing")).toBe(1);
    expect(linesOf("").at("name")).toBe(1);
  });

  it("counts on inside a text of several lines", () => {
    const sql = "SELECT day,\n       units\nFROM shop.sales\n";
    expect(lines.inText(0, "sql")).toBe(4);
    expect(lines.inText(sql.indexOf("FROM"), "sql")).toBe(6);
    expect(lines.inText(3, "measures", { named: "money" }, "expr")).toBe(11);
  });
});
