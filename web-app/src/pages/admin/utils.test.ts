import { describe, expect, it } from "vitest";
import { countOf, formatCount } from "./utils";

describe("formatCount", () => {
  it("groups thousands the same way everywhere", () => {
    expect(formatCount(154096)).toBe("154,096");
    expect(formatCount(24723)).toBe("24,723");
    expect(formatCount(0)).toBe("0");
    expect(formatCount(999)).toBe("999");
  });
});

describe("countOf", () => {
  it("agrees the noun with the number", () => {
    expect(countOf(1, "install")).toBe("1 install");
    expect(countOf(0, "install")).toBe("0 installs");
    expect(countOf(154096, "result")).toBe("154,096 results");
    expect(countOf(2, "match", "matches")).toBe("2 matches");
  });
});
