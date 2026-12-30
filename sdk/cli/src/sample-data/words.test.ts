/** What a data model shows of its words, its codes and its things, read off names and descriptions. */

import { describe, expect, it } from "vitest";
import { type Column, newColumn } from "./columns.js";
import { firmName, nameOf, personName, placeName, productName, townName } from "./names.js";
import { kindOf, plainName, singular, stemOf } from "./things.js";
import { isCode, lookOf, shareWords, wordsOf } from "./words.js";

const text = (name: string, says = "", samples: string[] = []): Column => ({
  ...newColumn(name),
  says,
  samples
});

const NONE = new Set<string>();

describe("the words of a column", () => {
  it.each([
    ["`soon`, `watch` or `fine`", ["fine", "soon", "watch"]],
    ["OPEN or CLOSED, as of last night.", ["OPEN", "CLOSED"]],
    ["SMALL, MEDIUM or LARGE for boxes. Empty for the others.", ["SMALL", "MEDIUM", "LARGE"]],
    ["The age in weeks: <2, 2-8 or >=8.", ["<2", "2-8", ">=8"]],
    ["Where it lies (shelf, back room, etc.)", ["shelf", "back room"]],
    // Another column's name, nothing, and a word alone.
    ["Taken from `on_hand` when it is not 'null'. The word 'late' is not used.", []],
    // A look, a place for a word and a piece of SQL.
    ["One of `YYYY-MM`, `<Store> total`, `max(day)`, `first` or `last`", ["first", "last"]]
  ])("are read out of %j", (says, words) => {
    expect(new Set(wordsOf(text("kind", says), new Set(["on_hand"])))).toEqual(new Set(words));
  });

  it("show what a code looks like, and not which codes there are", () => {
    const code = text("item_number", "The shop's own code, e.g. `CS-1001`.");
    expect(lookOf(code)).toBe("CS-1001");
    expect(wordsOf(code, NONE)).toEqual([]);
    const names = ["sku_ca", "asin_us_new", "item_number", "sku_count", "sku_name", "asin_notes"];
    expect(names.filter((name) => isCode({ name }))).toEqual(names.slice(0, 3));
  });

  it("stand in one order in all columns of one name, and fill those that show none", () => {
    const columns = [
      text("channel", "`phone`, `web` or `shop`"),
      text("channel", "", ["shop", "web"]),
      text("channel"),
      // Every table has a status of its own.
      text("status", "", ["open"]),
      text("status")
    ];
    shareWords(
      columns.map((column) => new Map([[column.name, column]])),
      NONE
    );
    expect(columns.map((column) => [...column.words])).toEqual([
      ["shop", "web", "phone"],
      ["shop", "web"],
      ["shop", "web", "phone"],
      ["open"],
      []
    ]);
  });
});

describe("a thing", () => {
  it.each([
    ["store", "place"],
    ["supplier", "firm"],
    ["part", "thing"],
    ["item_category", "group"],
    ["purchase_order", "record"],
    ["driver", "person"],
    ["created_by", "person"],
    ["whatever", "other"]
  ])("called %s is a %s", (name, kind) => {
    expect(kindOf(name).kind).toBe(kind);
  });

  it("is what its column is called without the way it names it", () => {
    expect(stemOf("item_number")).toBe("item");
    expect(stemOf("vendor_name")).toBe("vendor");
    expect(plainName("address__city")).toBe("city");
    expect([singular("categories"), singular("address")]).toEqual(["category", "address"]);
  });

  it("has a name no other has, however many there are, and no town that of a store", () => {
    const namesBy = (nameIt: (number: number) => string): string[] =>
      Array.from({ length: 400 }, (_, at) => nameIt(at + 1));
    for (const nameIt of [personName, productName, placeName, firmName, townName]) {
      expect(new Set(namesBy(nameIt)).size).toBe(400);
    }
    const stores = new Set(namesBy(placeName));
    expect(namesBy(townName).filter((town) => stores.has(town))).toEqual([]);
  });

  it("is called after its column when it has no names of its own", () => {
    expect(nameOf("campaign", 2, "campaign_name")).toBe("Weekend campaign");
    expect(nameOf("other", 7, "machine_name")).toBe("Morning machine 2");
    expect(nameOf("group", 2, "item_category")).toBe("Item category 2");
  });
});
