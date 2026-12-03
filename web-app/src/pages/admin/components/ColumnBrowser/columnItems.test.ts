import { describe, expect, it } from "vitest";
import { columnItems, nearEnd, pinnedRange } from "./columnItems";

describe("columnItems", () => {
  it("puts a heading before the first row of each group, and none for ungrouped rows", () => {
    const items = columnItems([
      { id: "a", group: "Provisioned" },
      { id: "b", group: "Provisioned" },
      { id: "c", group: "No database" },
      { id: "d" }
    ]);
    expect(items.map((i) => (i.kind === "heading" ? `#${i.label}` : i.index))).toEqual([
      "#Provisioned",
      0,
      1,
      "#No database",
      2,
      3
    ]);
  });
});

describe("pinnedRange", () => {
  const range = { startIndex: 10, endIndex: 20, overscan: 0, count: 3000 };

  it("adds the tab stop when it is scrolled out, in order", () => {
    expect(pinnedRange(range, 2500).at(-1)).toBe(2500);
    expect(pinnedRange(range, 0)[0]).toBe(0);
  });

  it("does not duplicate a tab stop already in view, or invent one", () => {
    const visible = pinnedRange(range, -1);
    expect(pinnedRange(range, 15)).toEqual(visible);
    expect(pinnedRange(range, 3000)).toEqual(visible);
  });
});

describe("nearEnd", () => {
  it("asks for more close to the bottom, not before", () => {
    expect(nearEnd({ scrollTop: 0, scrollHeight: 5000, clientHeight: 600 })).toBe(false);
    expect(nearEnd({ scrollTop: 4200, scrollHeight: 5000, clientHeight: 600 })).toBe(true);
  });
});
