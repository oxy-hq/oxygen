import { describe, expect, it } from "vitest";
import { compareLooks } from "./look.js";
import { type Cells, cardsOf, tableOf, textAt } from "./made-up-screen.js";
import type { Spot } from "./spot.js";

/** All that differs, each as `kind | where | what | before → after`. */
const found = (before: Spot[], after: Spot[]): string[] =>
  compareLooks(before, after)
    .filter(({ way }) => way !== "same")
    .map((one) => `${one.kind} | ${one.where} | ${one.what} | ${one.before} → ${one.after}`);

const ITEMS: Cells[] = [
  { Item: "CS-1001", "Order qty": ["1,512", "from 1,501"], Status: "Late" },
  { Item: "CS-1002", "Order qty": ["300", "from 288"], Status: "Covered" }
];
const [first, second] = ITEMS as [Cells, Cells];

describe("a list in two versions", () => {
  it("has a number that moved by its row and its column, wherever the row is now", () => {
    const moved = { ...first, "Order qty": ["1,308", "from 1,296"] };
    expect(found(tableOf(ITEMS), tableOf([second, moved]))).toEqual([
      "number | CS-1001 | Order qty | 1,512 → 1,308",
      "number | CS-1001 | Order qty | from 1,501 → from 1,296"
    ]);
    const same = compareLooks(tableOf(ITEMS), tableOf(ITEMS));
    expect(same.map(({ way }) => way)).toEqual(["same", "same", "same", "same"]);
  });

  it("knows a row by its words where the column of numbers comes first", () => {
    const ranked = (...rows: Array<[qty: string, item: string]>) =>
      tableOf(rows.map(([Qty, Item]) => ({ Qty, Item })));
    expect(
      found(
        ranked(["300", "Bamboo tray"], ["200", "Steel bottle"]),
        ranked(["200", "Steel bottle"], ["100", "Bamboo tray"])
      )
    ).toEqual(["number | Bamboo tray | Qty | 300 → 100"]);
  });

  it("knows a row that has no words of its own by all it says, and else by what it starts with", () => {
    const deliveries = Array.from({ length: 60 }, (_, at) => ({
      Day: `Nov ${(at % 3) + 1}`,
      Status: "Received",
      Boxes: String(at % 4)
    }));
    // One more of the same, wherever it stands, is one row more.
    const more = [...deliveries.slice(0, 1), ...deliveries];
    expect(found(tableOf(deliveries), tableOf(more))).toHaveLength(1);
    const days = (...sales: string[]) =>
      tableOf(sales.map((Sales, at) => ({ Day: `Nov ${at + 1}`, Sales })));
    expect(found(days("$300", "$240"), days("$300", "$210"))).toEqual([
      "number | Nov 2 | Sales | $240 → $210"
    ]);
  });

  it("does not take one item for another that has the same state", () => {
    const list = (late: string, qty: string) =>
      tableOf([
        { Status: "Late", Item: late, Qty: qty },
        { Status: "Covered", Item: "CS-1002", Qty: "240" },
        { Status: "Covered", Item: "CS-1003", Qty: "12" }
      ]);
    expect(found(list("CS-1001", "300"), list("CS-1009", "90"))).toEqual([
      "row | CS-1001 |  | CS-1001 → ",
      "row | CS-1009 |  |  → CS-1009"
    ]);
  });

  it("knows a shop that is in two tables, and does not call it by an amount", () => {
    const COSTS = { "Harbor Street": "+2.9 pts", "Mill Road": "-2.9 pts", Airport: "+0.4 pts" };
    const shops = Object.entries(COSTS);
    const against = (...targets: string[]) => [
      ...tableOf(shops.map(([Shop]) => ({ Shop, Sales: "$300" }))),
      ...tableOf(
        shops.map(([Shop, Cost], at) => ({ Shop, Cost, Target: targets[at] ?? "" })),
        400
      ).map((one) => ({ ...one, row: `${one.row} #2`, at: one.at.replace(" ::", " #2 ::") }))
    ];
    const was = against("-0.2 pts", "+1.1 pts", "+0.7 pts");
    expect(found(was, against("+0.4 pts", "+1.1 pts", "+0.7 pts"))).toEqual([
      "number | Harbor Street #2 | Target | -0.2 pts → +0.4 pts"
    ]);
  });

  it("has a column with another name, and its numbers are the same but for one that moved", () => {
    const list = (heading: string, ...quantities: string[]) =>
      tableOf(quantities.map((quantity, at) => ({ Item: `CS-100${at}`, [heading]: quantity })));
    const before = list("Order qty", "12", "300", "48", "7");
    const column = "column |  | To order | Order qty → To order";
    expect(found(before, list("To order", "12", "300", "48", "7"))).toEqual([column]);
    expect(found(before, list("To order", "12", "240", "48", "7"))).toEqual([
      "number | CS-1001 | To order | 300 → 240",
      column
    ]);
    // It may be the one with the names, and those are not looked for in another.
    const codes = ITEMS.map(({ Item = "", ...row }) => ({ "Item code": Item, ...row }));
    const names = compareLooks(tableOf(ITEMS), tableOf(codes)).map(({ where }) => where);
    expect([...new Set(names)]).toEqual(["CS-1001", "CS-1002", ""]);
  });

  it("says a new column once, and not in every row", () => {
    const more = ITEMS.map((row, at) => ({ ...row, "Runs out": `Dec ${at + 3}` }));
    expect(found(tableOf(ITEMS), tableOf(more))).toEqual(["column |  | Runs out |  → Runs out"]);
    expect(found(tableOf(more), tableOf(ITEMS))).toEqual(["column |  | Runs out | Runs out → "]);
  });

  it("has a cell that is empty now, and other words in another", () => {
    const { "Order qty": _, ...without } = first;
    expect(found(tableOf(ITEMS), tableOf([without, { ...second, Status: "Order later" }]))).toEqual(
      [
        "words | CS-1002 | Status | Covered → Order later",
        "number | CS-1001 | Order qty | 1,512 → ",
        "words | CS-1001 | Order qty | from 1,501 → "
      ]
    );
  });

  it("calls no cell empty that says something else now, or something more", () => {
    const items = (...cells: Cells[]) =>
      tableOf(cells.map((cell, at) => ({ Item: `Bowl ${at + 1}`, ...cell })));
    // The column in dollars is gone, and the one in percent has its name.
    const costs = [
      ["$2.38", "46.4%"],
      ["$1.90", "31.0%"]
    ].map(([Cost = "", Share = ""]) => ({ Cost, "Cost %": Share }));
    const shares = costs.map((cost) => ({ Cost: cost["Cost %"] }));
    expect(found(items(...costs), items(...shares))).toEqual([
      "column |  | Cost % | Cost % → ",
      "words | Bowl 1 | Cost | $2.38 → ",
      "words | Bowl 2 | Cost | $1.90 → "
    ]);
    expect(found(items({ Done: "100%" }), items({ Done: ["80+", "100%"] }))).toEqual([
      "words | Bowl 1 | Done |  → 80+"
    ]);
  });

  it("is the same when the words of a row only changed places", () => {
    const filed = (...said: string[]) => tableOf([{ Item: "CS-1001", Filed: said }]);
    expect(found(filed("Kiosk", "Dana", "Dec 3"), filed("Dana", "Dec 3", "Kiosk"))).toEqual([]);
    const byDana = tableOf([{ Item: "CS-1001", Filed: ["Kiosk", "Dec 3"], By: "Dana" }]);
    expect(found(filed("Kiosk", "Dana", "Dec 3"), byDana)).toEqual(["column |  | By |  → By"]);
  });
});

describe("two ways to write the same", () => {
  it("counts rows only in a list that both versions have, and says the words of another", () => {
    const [cards, list] = [cardsOf([[["Bamboo tray"], ["42", "in stock"]]]), tableOf([first])];
    expect(found(cards, [...cards, ...list]).filter((one) => /^row/.test(one))).toEqual([]);
    expect(found(tableOf([second]), tableOf(ITEMS))).toEqual(["row | CS-1001 |  |  → CS-1001"]);
  });

  it("takes two texts at one place for one that was written anew only when they share words", () => {
    const title = (text: string) => [textAt("main0>h10", text)];
    const [week, month] = ["Orders of the week", "Orders of the month"];
    expect(found(title(week), title(month))).toEqual([`words |  |  | ${week} → ${month}`]);
    expect(found(title(week), title("What to return"))).toEqual([
      `words |  |  | ${week} → `,
      "words |  |  |  → What to return"
    ]);
    expect(found(title("v1.4.2"), title("v1.4.3"))).toEqual(["words |  |  | v1.4.2 → v1.4.3"]);
  });

  it("reads one label in two pieces, and dots or capitals that are others, as the same", () => {
    const label = [textAt("main0>b0", "ON OPEN POs")];
    const pieces = [textAt("main0>b0", "On open PO"), textAt("main0>b0>i0", "s", 0, 80)];
    expect(found(label, pieces)).toEqual([]);
    expect(
      found([textAt("main0>i1", "Dana · Dec 3")], [textAt("main0>i1", "Dana, Dec 3")])
    ).toEqual([]);
  });
});

describe("what is in no list, in two versions", () => {
  const card = (name: string, ...fields: string[][]) => [[name], ...fields];
  const harbor = card("Harbor", ["Units", "18"], ["Boxes", "7"]);
  const mesa = card("Mesa", ["Units", "31"], ["Boxes", "12"]);

  it("has a number that moved by its card and the words beside it, wherever the card is now", () => {
    const now = card("Harbor", ["Boxes", "7"], ["Units", "21"]);
    expect(found(cardsOf([harbor, mesa]), cardsOf([mesa, now], "li"))).toEqual([
      "number | Harbor | Units | 18 → 21"
    ]);
    // Of one card alone the new page does not say what it is.
    expect(found(cardsOf([harbor, mesa]), cardsOf([now], "li"))).toContain(
      "number | Harbor | Units | 18 → 21"
    );
  });

  it("never holds a number against that of another card", () => {
    const pier = card("Pier", ["Units", "9"], ["Boxes", "4"]);
    const changes = found(cardsOf([harbor, mesa]), cardsOf([harbor, pier]));
    expect(changes.filter((one) => one.startsWith("number"))).toEqual([]);
    expect(changes).toContain("words | Mesa | Units | 31 → ");
    expect(changes).toContain("words | Pier | Units |  → 9");
  });

  it("does not guess which of several numbers alike is gone", () => {
    const bare = (...numbers: string[]) => cardsOf(numbers.map((number) => [[number]]));
    expect(found(bare("12", "25", "61"), bare("25", "44"))).toEqual([
      "words |  |  | 12 → ",
      "words |  |  | 61 → ",
      "words |  |  |  → 44"
    ]);
    // One of these two went to another card, and what is left there need not be the other.
    const sales = (inHarbor: string[], inMesa: string[]) =>
      cardsOf([card("Harbor", ["Sales", ...inHarbor]), card("Mesa", ["Sales", ...inMesa])]);
    expect(found(sales(["$14", "$3"], ["$5"]), sales(["$16"], ["$3", "$5"]))).toEqual([
      "words | Harbor | Sales | $14 → ",
      "words | Harbor | Sales |  → $16"
    ]);
  });

  it("knows a number under another label, whether it moved or not", () => {
    const tiles = (name: string, total: string) =>
      cardsOf([card(name, [total]), card("Orders", ["42"])]);
    expect(found(tiles("Net sales", "$14.9M"), tiles("All sales", "$14.9M"))).toEqual([
      "words |  |  | Net sales → All sales"
    ]);
    expect(found(tiles("Net sales", "$14.9M"), tiles("All sales", "$16.2M"))).toEqual([
      "words |  |  | Net sales → All sales",
      "number |  | All sales | $14.9M → $16.2M"
    ]);
  });

  it("holds it against none under other words, though each is the only one of its kind", () => {
    const old = [card("Margin", ["$519"], ["-19.7%"]), card("Too low", ["$36"])];
    const now = [card("Over target", ["$412"], ["6 items"]), card("Food cost", ["26.0%"])];
    const changes = found(cardsOf(old), cardsOf(now));
    expect(changes.filter((one) => one.startsWith("number"))).toEqual([]);
    expect(changes).toContain("words |  | Margin | -19.7% → ");
    expect(changes).toContain("words |  | Food cost |  → 26.0%");
  });

  it("knows it among new numbers, too, where it is the only one of its kind beside the label", () => {
    const sales = (label: string, cards: Record<string, string[]>, ...more: string[][]) =>
      cardsOf(Object.entries(cards).map(([name, told]) => card(name, [label, ...told], ...more)));
    const before = { Harbor: ["$14M"], Mesa: ["$3M"], Pier: ["$5M"], Reef: ["$2M", "$8M"] };
    const after = { Harbor: ["$16M"], Pier: ["$6M"], Mesa: ["40%"], Reef: ["$1M", "$9M"] };
    const changes = found(
      sales("Net sales", before, ["Costs", "$12M"]),
      sales("All sales", after, ["Spend", "$13M"], ["Cards", "$4M"], ["Tips", "$7M"])
    );
    expect(changes.filter((one) => /^number.*sales/.test(one))).toEqual([
      "number | Harbor | All sales | $14M → $16M",
      "number | Pier | All sales | $5M → $6M"
    ]);
  });

  it("says nothing of words that only stand elsewhere", () => {
    const [note, total] = ["Price agreed for the quarter", ["Total", "$233"]];
    const [before, after] = [[[[note], total]], [[total], [["Late"], [note]]]];
    expect(found(cardsOf(before), cardsOf(after))).toEqual(["words |  |  |  → Late"]);
  });

  it("says of a chart that is drawn another way no more than that", () => {
    const chart = (...marks: string[]) =>
      marks.map((text, at) => textAt(`main0>svg0>g${at}>text0`, text, 0, at * 70));
    const [weeks, days] = [chart("Nov 3", "Nov 8", "$5K"), chart("Nov 4", "Nov 11", "$10K")];
    expect(found(weeks, days)).toEqual([
      "words |  | a chart | Nov 3 Nov 8 $5K → Nov 4 Nov 11 $10K"
    ]);
  });

  it("leaves out what nobody can see, and what says nothing", () => {
    const hidden = { ...textAt("main0>b0", "300"), width: 0 };
    expect(found([hidden], [{ ...hidden, text: "240" }, textAt("main0>i1", ", ")])).toEqual([]);
  });
});
