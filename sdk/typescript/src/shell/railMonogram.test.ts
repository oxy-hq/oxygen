import { describe, expect, it } from "vitest";
import { railMonogram } from "./railMonogram";

describe("railMonogram", () => {
  it("takes the first letters of the first two words, as Oxygen's AppMark does", () => {
    expect(railMonogram("Catering Orders")).toBe("CO");
    expect(railMonogram("  food cost   tracker ")).toBe("FC");
  });

  it("keeps one letter for a one-word name and a stand-in for an empty one", () => {
    expect(railMonogram("Inventory")).toBe("I");
    expect(railMonogram("   ")).toBe("?");
  });
});
