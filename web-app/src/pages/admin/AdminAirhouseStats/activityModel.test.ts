import { describe, expect, it } from "vitest";
import { lockIsLong, optionalDuration, parseView, shares, viewNote } from "./activityModel";

describe("parseView", () => {
  it("takes the four views and falls back to running", () => {
    expect(parseView("top")).toBe("top");
    expect(parseView("failed")).toBe("failed");
    expect(parseView("nope")).toBe("running");
    expect(parseView(null)).toBe("running");
  });
});

describe("viewNote", () => {
  it("states the slow threshold once, and that literals are hidden", () => {
    expect(viewNote("slow", 1000)).toContain(
      "The 100 slowest statements that took 1.0 s or longer, last hour."
    );
    expect(viewNote("slow", null)).toContain("The 100 slowest statements");
    expect(viewNote("running", 1000)).toContain("Literal values are replaced by ?.");
  });
});

describe("viewNote limits", () => {
  it("says that the slow, failed and top lists hold at most 100, in words", () => {
    expect(viewNote("slow", 1000)).toContain("may have more behind it");
    expect(viewNote("failed", null)).toContain("The 100 newest statements");
    expect(viewNote("top", null)).toContain("The 100 statements with the most total time");
    expect(viewNote("running", null)).not.toContain("100");
  });
});

describe("lockIsLong", () => {
  it("needs both a waiter and more than a minute", () => {
    expect(lockIsLong({ held_ms: 61_000, waiting: 1 })).toBe(true);
    expect(lockIsLong({ held_ms: 61_000, waiting: 0 })).toBe(false);
    expect(lockIsLong({ held_ms: 60_000, waiting: 3 })).toBe(false);
    expect(lockIsLong({ held_ms: 5_000, waiting: 3 })).toBe(false);
  });
});

describe("shares", () => {
  it("is each total's share of the largest", () => {
    expect(shares([50, 100, 25])).toEqual([0.5, 1, 0.25]);
    expect(shares([0, 0])).toEqual([0, 0]);
    expect(shares([])).toEqual([]);
  });
});

describe("optionalDuration", () => {
  it("draws a dash for a time that was not measured, and not 0 ms", () => {
    expect(optionalDuration(null)).toBe("—");
    expect(optionalDuration(0)).toBe("0 ms");
    expect(optionalDuration(1500)).toBe("1.5 s");
  });
});
