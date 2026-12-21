import { describe, expect, it } from "vitest";
import { afterRead, hasLeft, LEFT_AFTER_MS, liveBaseline, peopleCount, screensNow } from "./live";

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

describe("afterRead", () => {
  const watching = { lastNewAt: 0, leftAt: null };

  it("stays live through a short quiet, and calls the person gone after the whole wait", () => {
    expect(afterRead(watching, 0, LEFT_AFTER_MS - 1)).toBe(watching);
    expect(afterRead(watching, 0, LEFT_AFTER_MS)).toEqual({ lastNewAt: 0, leftAt: 0 });
  });

  it("keeps the time they went quiet while they stay gone", () => {
    const gone = { lastNewAt: 0, leftAt: 0 };
    expect(afterRead(gone, 0, LEFT_AFTER_MS * 5)).toBe(gone);
  });

  it("is live again, from now, as soon as something new arrives", () => {
    const gone = { lastNewAt: 0, leftAt: 0 };
    expect(afterRead(gone, 3, 420_000)).toEqual({ lastNewAt: 420_000, leftAt: null });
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
