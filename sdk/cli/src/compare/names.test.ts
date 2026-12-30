import { describe, expect, it } from "vitest";
import { cardsOf, textAt } from "./made-up-screen.js";
import { namedTexts } from "./names.js";
import type { Spot } from "./spot.js";

/** What a number is called, and what it is in. */
function called(screen: Spot[], number: string): string {
  const text = namedTexts(screen).find((one) => one.text === number);
  return `${text?.what} | ${text?.where}`;
}

describe("what a number is called", () => {
  it("has the words beside it and the title of its card, whatever stands first there", () => {
    const cards = ["Harbor Metals", "Blue Heron", "Pier Nine"].map((supplier, at) => [
      ["Vendor", supplier],
      ["Units", `${at + 1}00`, "Weight", `${at + 1} kg`],
      [`${at + 1}0`, "Boxes"]
    ]);
    // Where these have their names, tiles that are made another way have only a mark.
    const tile = (...first: string[]) => [first, ["Total", "$9"]];
    const tiles = cardsOf([tile("Orders", "Late"), tile("Orders")], "li");
    // The page has one of the names in another place, too.
    const screen = [...cardsOf(cards), ...tiles, textAt("main0>ul9>li0", "Pier Nine")];
    expect(called(screen, "200")).toBe("Units | Blue Heron");
    expect(called(screen, "2 kg")).toBe("Weight | Blue Heron");
    expect(called(screen, "30")).toBe("Boxes | Pier Nine");
    expect(called(screen, "$9")).toBe("Total | ");
  });

  it("is in the smallest thing that has a name, and a thing is not named by one of its parts", () => {
    const supplier = (name: string, at: number, ...items: string[]) => [
      textAt(`main0>section${at}>h30`, `${items.length} items to order`, at * 200),
      textAt(`main0>section${at}>b1`, `$${at + 1},000`, at * 200, 300),
      ...items.map((item, line) =>
        textAt(`main0>section${at}>ul2>li${line}>b0`, `${name} ${item}`, at * 200 + 30 * line + 30)
      )
    ];
    const screen = [
      ...supplier("Oak", 0, "tray", "shelf"),
      ...supplier("Pine", 1, "box", "lamp", "tray")
    ];
    expect(called(screen, "$2,000")).toBe("next to “… items to order” | ");
  });

  it("is not called by what it is held against, or by a button beside it", () => {
    const tile = [
      textAt("main0>div0>h30", "Total sales"),
      textAt("main0>div0>b1", "$14.9M", 40),
      textAt("main0>div0>span2", "vs last year", 40, 60),
      textAt("main0>div0>button3", "Export", 20)
    ];
    expect(called(tile, "$14.9M")).toBe("Total sales | ");
  });

  it("is only next to words that count something else", () => {
    const line = [
      textAt("main0>p0", "items to order from 13 suppliers"),
      textAt("main0>p0>b0", "$1.2M", 0, 300)
    ];
    expect(called(line, "$1.2M")).toBe("next to “items to order from … suppl…” | ");
    // In a card, the title says more than that.
    const cards = ["Harbor", "Mesa"].map((name, at) => [[name], [`${at + 2} late`, `$${at + 1}`]]);
    expect(called(cardsOf(cards), "$2")).toBe(" | Mesa");
  });

  it("has no words for a name in a long list when they are how one thing is today", () => {
    const priceOn = (menu: (at: number) => string[]) =>
      called(
        cardsOf(Array.from({ length: 12 }, (_, at) => [[`Dish ${"abcdefghijkl"[at]}`], menu(at)])),
        "$4.50"
      );
    const price = (at: number) => `$${at}.50`;
    const today = (at: number) => (at === 4 ? ["High cost", price(at)] : [price(at)]);
    expect(priceOn(today)).toBe(" | Dish e");
    expect(priceOn((at) => ["Plate cost", price(at)])).toBe("Plate cost | Dish e");
  });
});
