import { expect, it } from "vitest";
import type { Way } from "./again.js";
import type { Control } from "./parts.js";
import { Turns } from "./turns.js";

const way: Way = { screen: "settings", isPhone: false, steps: [] };

/** A `Save` on a card of the settings. */
const save = (under: string, more: Partial<Control> = {}): Control => ({
  id: 1,
  key: `Save under ${under}`,
  kind: "button",
  name: "Save",
  like: "button<P",
  says: "Save",
  under,
  worth: 8,
  state: "",
  off: false,
  chosen: false,
  turn: 2,
  ...more
});
const cards = ["Hours", "Prices", "Staff", "Alerts", "Tax"];

/** Which of them have a turn, one after another. */
const turnsOf = (all: Control[], turns = new Turns(), on = way) =>
  all.filter((one) => turns.take(one, on)).map(({ key }) => key);

it("presses the same words again under another heading, a few times, and says what it leaves", () => {
  const turns = new Turns();
  const all = cards.map((under) => save(under));
  expect(turnsOf([...all, ...all], turns)).toEqual(all.slice(0, 4).map(({ key }) => key));
  expect(turns.alike).toEqual([
    {
      place: "/settings",
      way: ["Save"],
      why: "left out, as something made like it was pressed"
    }
  ]);
});

it("presses one of what stands under one heading, on whatever screen, and as many as it is worth", () => {
  const rows = ["Milk", "Eggs"].map((row) => save("Stock", { key: row, name: `Save ${row}` }));
  expect(turnsOf(rows)).toEqual(["Milk"]);
  const turns = new Turns();
  expect(turnsOf(rows, turns)).toEqual(["Milk"]);
  expect(turnsOf(rows, turns, { ...way, screen: "orders" })).toEqual([]);
  const exports = cards.map((says) => save("Reports", { key: says, says, worth: 3 }));
  expect(turnsOf(exports)).toEqual(["Hours", "Prices", "Staff"]);
});

it("does not say that a link was left out, nor what had its turn elsewhere", () => {
  const turns = new Turns();
  const links = cards.map((says) => save("", { key: says, says, kind: "link", worth: 1 }));
  turnsOf(links, turns);
  expect(turns.alike).toEqual([]);
  turnsOf([save("Hours")], turns);
  turnsOf([save("Hours")], turns, { ...way, screen: "hours" });
  expect(turns.alike).toEqual([]);
});

it("gives back the turn of what was off, and leaves out on a phone what a desk has", () => {
  const turns = new Turns();
  const off = save("Hours", { off: true });
  expect(turns.take(off, way)).toBe(true);
  turns.giveBack(off, way);
  expect(turnsOf([off, save("Hours")], turns)).toEqual(["Save under Hours"]);
  expect(turnsOf([save("Prices")], turns, { ...way, isPhone: true })).toEqual([]);
});
