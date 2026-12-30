import { describe, expect, it } from "vitest";
import type { Switch } from "./shapes.js";
import { ownViews, sharedViews, switchFor } from "./switches.js";

/** Some switches of which the first is on. */
const group = (...labels: string[]): Switch[] =>
  labels.map((label, id) => ({ label, id, on: id === 0 }));

const views = (before: Switch[], after: Switch[]) => sharedViews([[before], [after]])[0] ?? [];

const inCard = (card: string, ...labels: string[]): Switch[] =>
  group(...labels).map((one) => ({ ...one, card }));

/** In which cards the two versions press each view that both have: `Sales Week, Sales Week`. */
const pressedIn = (before: Switch[][], after: Switch[][]): string[] =>
  sharedViews([before, after])
    .flat()
    .filter(({ isFirst }) => !isFirst)
    .map((view) =>
      [switchFor(before, view, 0), switchFor(after, view, 1)]
        .map((one) => `${one?.card} ${one?.label}`)
        .join(", ")
    );

describe("the switches two versions share", () => {
  it("knows a switch by its word when the count on it is another", () => {
    const [, china] = views(group("All 59", "China 12"), group("All 61", "China 14"));
    expect(china?.label).toBe("China 14");
    expect(china && switchFor([group("All 59", "China 12")], china, 0)?.label).toBe("China 12");
  });

  it("tells switches apart that differ in nothing but a number", () => {
    const shared = views(group("7d", "30d", "90d"), group("7d", "30d", "60d", "90d"));
    expect(shared.map(({ label }) => label)).toEqual(["7d", "30d", "90d"]);
  });

  it("knows the switches of a second card that has the same, and two that are four now", () => {
    const cards = [group("Week 7", "Month 29"), group("Week 2", "Month 8")];
    const months = sharedViews([cards, cards]).map(
      ([, month]) => month && switchFor(cards, month, 1)
    );
    expect(months.map((month) => month?.label)).toEqual(["Month 29", "Month 8"]);
    const [two, four] = [group("Open", "Done"), group("Open", "Done", "Late", "All")];
    for (const shared of [views(two, four), views(four, two)])
      expect(shared.map(({ label }) => label)).toEqual(["Open", "Done"]);
  });

  it("holds the tabs of a card against those of the card with the same heading, wherever it is", () => {
    const [two, four] = [
      ["Today", "Week"],
      ["Today", "Week", "Month", "Year"]
    ];
    const [sales, waste] = [inCard("Sales 12", ...two), inCard("Waste", ...two)];
    const more = inCard("Sales 15", ...four);
    const both = ["Sales 12 Week, Sales 15 Week", "Waste Week, Waste Week"];
    expect(pressedIn([sales, waste], [more, waste])).toEqual(both);
    expect(pressedIn([sales, waste], [waste, more])).toEqual([...both].reverse());
    // The other card had already what this one gets.
    const full = inCard("Waste", ...four);
    expect(pressedIn([sales, full], [more, full])[0]).toBe(both[0]);
    // A card that is new has nothing to be held against, one with another heading has.
    expect(pressedIn([sales], [waste, more])).toEqual([both[0]]);
    const renamed = inCard("Thrown away", ...two);
    expect(pressedIn([waste], [renamed])).toEqual(["Waste Week, Thrown away Week"]);
    // On its own page it is found again under any heading: that may say which tab is on.
    const [week] = sharedViews([[waste], [waste]]).flatMap(([, view]) => view ?? []);
    expect(week && switchFor([renamed], week, 1)?.card).toBe("Thrown away");
  });

  it("looks at the view that only one version opens with", () => {
    const now = group("All", "Late").map((one) => ({ ...one, on: !one.on }));
    expect(views(group("All", "Late"), group("All", "Late"))).toMatchObject([
      { label: "All", isFirst: true },
      { label: "Late", isFirst: false }
    ]);
    expect(views(group("All", "Late"), now).map(({ isFirst }) => isFirst)).toEqual([false, false]);
  });

  it("has the menus of each version among its own views, as what is in one may be another thing", () => {
    const menu = [{ label: "More", id: 9, on: false }];
    expect(sharedViews([[menu], [menu]])).toEqual([]);
    const own = ownViews([group("Plan", "Notes", "New"), menu], [group("Plan", "Notes"), menu]);
    expect(own.map(({ label }) => label)).toEqual(["New", "More"]);
  });

  it("leaves out a view that one version does not have, and another group altogether", () => {
    const [old, states] = [group("Plan", "Notes", "Old"), group("All", "Late", "Covered")];
    const now = group("Plan", "Notes", "New");
    const shared = sharedViews([
      [states, old],
      [now, group("Today", "This week")]
    ]);
    expect(shared.map((all) => all.map(({ label }) => label))).toEqual([["Plan", "Notes"]]);
  });
});
