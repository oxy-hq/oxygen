import { beforeAll, describe, expect, it } from "vitest";
import type { Comparison } from "./compare.js";
import { cardsOf, tableOf, textAt } from "./made-up-screen.js";
import { comparedWith, FEWER, type MadeUpScreen, ORDERS, walked } from "./made-up-walk.js";
import type { Spot } from "./spot.js";
import { summaryOf } from "./summary.js";
import { terminalLines } from "./terminal.js";

/** What is said of one screen that has these texts in the two versions, without its name. */
async function said(
  before: Spot[],
  after: Spot[],
  more: Partial<MadeUpScreen> = {},
  phones?: [Spot[], Spot[]]
): Promise<string[]> {
  const appWith = (texts: Spot[], its = {}) => ({ "": { views: { "": texts }, ...its } });
  const { screens } = await walked(
    appWith(before),
    appWith(after, more),
    phones && [appWith(phones[0]), appWith(phones[1])]
  );
  const { comparison } = await comparedWith(ORDERS, ORDERS);
  const lines = terminalLines({ ...comparison, screens: screens.map(summaryOf), notes: [] }, 120);
  return lines.slice(3, -1).map((line) => line.trim());
}

describe("what the command prints", () => {
  beforeAll(() => {
    process.env.NO_COLOR = "1";
  });

  it("says what moved on each screen, and which screens are the same", async () => {
    const { comparison } = await comparedWith(ORDERS, FEWER);
    expect(terminalLines({ ...comparison, newScreens: ["Suppliers"] }, 120)).toEqual([
      "Order plan: what is in this folder, against origin/main (1a2b3c4)    same made-up data for both",
      "",
      "Order plan",
      "  Order qty             1 of 2 lower   CS-1001  1,512 → 1,308",
      "  Order qty, “from …”   1 of 2 lower   CS-1001  1,501 → 1,296",
      "  Est. cost             1 of 2 lower   CS-1001  $6,804 → $5,886",
      "  1 row fewer: CS-1003",
      "  “Covered” is now “Later” in 1 row of Status",
      "  3 numbers are the same",
      "",
      "Suppliers is a new screen",
      "The same words and numbers: Stock (1 number)",
      "note  the data model changed too"
    ]);
  });

  it("counts which way the numbers of a column went, and shows the largest", async () => {
    const costs = (...all: string[]) =>
      tableOf(all.map((Cost, at) => ({ Item: `CS-100${at}`, Cost })));
    const [line] = await said(
      costs("$10", "$900", "$20", "$30", "$40", "$50"),
      costs("$9", "$600", "$2,000", "$20", "—", "$50")
    );
    expect(line).toBe(
      "Cost   3 of 6 lower, 1 higher, 1 now empty   CS-1002  $20 → $2,000    CS-1001  $900 → $600    +3"
    );
  });

  it("says of words in rows how many, and of others each", async () => {
    const list = (...all: string[]) =>
      tableOf(all.map((Status, at) => ({ Item: `CS-100${at}`, Status })));
    const screen = (title: string, ...states: string[]) => [
      textAt("main0>h10", title),
      textAt("main0>svg1>text0", states[0] ?? ""),
      ...list(...states)
    ];
    expect(
      await said(
        screen("Order plan", "Late", "Covered", "Covered", "Covered"),
        screen("What to order", "Rising", "Order later", "Order later", "Covered")
      )
    ).toEqual([
      "“Covered” is now “Order later” in 2 rows of Status, “Late” is now “Rising” in 1",
      "“Late” is now “Rising” on a chart",
      "“Order plan” is now “What to order”",
      "no number is on it in both versions"
    ]);
  });

  it("counts the rows of each way that a word went, and those of all the others together", async () => {
    const list = (...all: string[]) =>
      tableOf(all.map((Status, at) => ({ Item: `CS-100${at}`, Status })));
    const [line] = await said(
      list("Later", "Later", "Soon", "Soon", "Soon", "Late", "Lost"),
      list("Soon", "Soon", "Now", "Now", "Now", "Now", "Found")
    );
    expect(line).toBe(
      "“Soon” is now “Now” in 3 rows of Status, “Later” is now “Soon” in 2, +2 others"
    );
  });

  it("tells a sign that changes what a number says", async () => {
    const cards = (sum: string) => cardsOf([[["Orders", "12"]], [["To order now", sum]]]);
    const saidOf = async (was: string, is: string) => (await said(cards(was), cards(is)))[0];
    expect(await saidOf("$233", "€233")).toMatch(/^To order now +\$233 → €233$/);
    expect(await saidOf("31%", "31")).toMatch(/^To order now +31% → 31$/);
    expect(await saidOf("▲ 5", "▼ 5")).toMatch(/^To order now +▲ 5 → ▼ 5$/);
    expect(await saidOf("$233", "€212")).toBe("gone: numbers “$233”");
    expect(await saidOf("31% of sales", "31 of sales")).toBe("“31% of sales” is now “31 of sales”");
    expect(await saidOf("Low", "low.")).toBeUndefined();
  });

  it("says numbers that only one version has apart from its words", async () => {
    const [list, sum] = [tableOf(ORDERS), textAt("main0>b0", "$90")];
    const more = [...list, sum, textAt("main0>i1", "Sold today", 300)];
    expect((await said(list, more)).slice(0, 2)).toEqual([
      "new: numbers “$90”",
      "new: “Sold today”"
    ]);
  });

  it("does not call gone what may be in a view that nobody opened", async () => {
    const list = tableOf(ORDERS);
    const weeks = Array.from({ length: 14 }, (_, at) => [`Week ${at + 1}`, list]);
    const views = { All: list, ...Object.fromEntries(weeks) };
    const [line] = await said([...list, textAt("main0>p1", "Agreed prices", 300)], list, { views });
    expect(line).toBe("not on the first view any more: “Agreed prices”");
  });

  it("says no more than how much differs where the two versions ask different sources", async () => {
    const { comparison } = await comparedWith(ORDERS, FEWER);
    const above = ["the two versions ask different sources"];
    const lines = terminalLines({ ...comparison, above, leftSources: ["prices"] }, 120);
    expect(lines.slice(1, 4)).toEqual([
      above[0],
      "",
      "Order plan: 5 things not the same, in the report"
    ]);
  });

  it("does not say that no number moved when one did on a phone", async () => {
    const list = tableOf(ORDERS);
    const phone = (days: number) =>
      cardsOf([
        [
          ["Days left", `40 units · $${days} · late · ${days} d in all`],
          ["Cost", `· $${days}`, `now (${days} d late)`]
        ]
      ]);
    expect(await said(list, list, {}, [phone(12), phone(9)])).toEqual([
      "on a phone also   3 lower   Days left  $12 · 12 → $9 · 9    Cost  $12 → $9    Cost  12 → 9",
      "9 numbers are the same"
    ]);
  });

  it("says how much it could not compare, where that is most of a screen", async () => {
    const sales = [["Sales", "$90"]];
    const after = cardsOf([sales, [["Guests", "120", "48"]]]);
    expect((await said(cardsOf([sales]), after)).at(-1)).toBe(
      "no number moved: 1 number is the same, 2 have nothing to compare with"
    );
  });

  it("says what was wrong with the page itself", async () => {
    const list = tableOf(ORDERS);
    const wrong = { stops: ["no item 12"], restless: true };
    expect(await said(list, list, wrong)).toEqual([
      "only the new version stops with: no item 12",
      "the new version was still changing after a minute: not all may be compared",
      "no number moved: 9 numbers are the same"
    ]);
  });

  it("does not call a screen the same without more when what is around it differs", async () => {
    const { comparison } = await comparedWith(ORDERS, ORDERS);
    const screens = comparison.screens.map((screen, at) => ({ ...screen, around: at }));
    const lines = terminalLines({ ...comparison, screens }, 120);
    expect(lines).toContain("The same words and numbers: Order plan (9 numbers)");
    expect(lines).toContain("Otherwise the same words and numbers: Stock (1 number)");
  });

  it("stays within the width of the terminal", async () => {
    const long = Array.from({ length: 1200 }, (_, at) => ({
      Item: `CS-${1001 + at}`,
      "Order qty": "1,512"
    }));
    const { comparison } = await comparedWith(
      long,
      long.map((row) => ({ ...row, "Order qty": "1,308" }))
    );
    const lineAt = (width: number, of: Comparison) => terminalLines(of, width)[3] ?? "";
    for (let width = 70; width <= 120; width += 10) {
      const line = lineAt(width, comparison);
      expect(line).toMatch(/^ {2}Order qty {3}1,200 of 1,200 lower {3}CS-1001 .* {4}\+1,19\d$/);
      expect(line.length).toBeLessThanOrEqual(width);
    }
  });
});
