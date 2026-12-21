import { describe, expect, it } from "vitest";
import { undrawnClicksOf, undrawnOf, undrawnSentence } from "./drawnClicks";

describe("undrawnOf", () => {
  it("splits what the map leaves out into other regions and fixed bars", () => {
    const u = undrawnOf({
      scroller: "main",
      totalClicks: 635,
      drawnClicks: 478,
      viewportClicks: 63,
      regions: [
        { scroller: "main", clicks: 478 },
        { scroller: "div.board", clicks: 80 },
        { scroller: "", clicks: 14 }
      ]
    });
    expect(u).toEqual({
      drawn: 478,
      total: 635,
      otherRegions: 94,
      fixed: 63,
      regions: [
        { name: "div.board", clicks: 80 },
        { name: "the page", clicks: 14 }
      ]
    });
    expect(undrawnSentence(u as NonNullable<typeof u>)).toBe(
      "Showing 478 of 635 clicks: 94 in other regions, 63 on fixed bars."
    );
  });

  it("names only the part that has clicks", () => {
    const fixedOnly = undrawnOf({ totalClicks: 12, drawnClicks: 10, viewportClicks: 2 });
    expect(undrawnSentence(fixedOnly as NonNullable<typeof fixedOnly>)).toBe(
      "Showing 10 of 12 clicks: 2 on fixed bars."
    );
    const regionsOnly = undrawnOf({ totalClicks: 12, drawnClicks: 11 });
    expect(undrawnSentence(regionsOnly as NonNullable<typeof regionsOnly>)).toBe(
      "Showing 11 of 12 clicks: 1 in other regions."
    );
  });

  it("is nothing when the map holds every click, or the server does not count them", () => {
    expect(undrawnOf({ totalClicks: 5, drawnClicks: 5, viewportClicks: 0 })).toBeNull();
    expect(undrawnOf({})).toBeNull();
    expect(undrawnOf({ totalClicks: 5 })).toBeNull();
  });
});

describe("undrawnClicksOf", () => {
  it("counts an element's clicks off the map, and says nothing without the count", () => {
    expect(undrawnClicksOf({ element: "a", clicks: 9, sessions: 1, drawnClicks: 4 })).toBe(5);
    expect(undrawnClicksOf({ element: "a", clicks: 9, sessions: 1, drawnClicks: 9 })).toBe(0);
    expect(undrawnClicksOf({ element: "a", clicks: 9, sessions: 1 })).toBeNull();
  });
});
