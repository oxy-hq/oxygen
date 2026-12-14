import { describe, expect, it } from "vitest";
import { hasLeft, LEFT_AFTER_MS, liveBaseline, peopleCount, screensNow } from "./live";

describe("screensNow", () => {
  it("counts people per screen, busiest first, then by path", () => {
    expect(
      screensNow([
        { currentPath: "/b" },
        { currentPath: "/a" },
        { currentPath: "/checklists" },
        { currentPath: "/checklists" },
        { currentPath: "" }
      ])
    ).toEqual([
      { path: "/checklists", people: 2 },
      { path: "/", people: 1 },
      { path: "/a", people: 1 },
      { path: "/b", people: 1 }
    ]);
    expect(screensNow([])).toEqual([]);
  });
});

describe("hasLeft", () => {
  it("calls a person gone once nothing new came for the whole wait", () => {
    expect(hasLeft(0, LEFT_AFTER_MS - 1)).toBe(false);
    expect(hasLeft(0, LEFT_AFTER_MS)).toBe(true);
  });
});

describe("liveBaseline", () => {
  it("starts from the newest event read, in any order", () => {
    expect(liveBaseline([{ timestamp: 5 }, { timestamp: 9 }, { timestamp: 7 }])).toBe(9);
    expect(liveBaseline([])).toBeNull();
  });
});

describe("peopleCount", () => {
  it("says person or people", () => {
    expect(peopleCount(1)).toBe("1 person");
    expect(peopleCount(0)).toBe("0 people");
    expect(peopleCount(3)).toBe("3 people");
  });
});
