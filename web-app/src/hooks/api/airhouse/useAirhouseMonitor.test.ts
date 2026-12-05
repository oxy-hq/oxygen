// @vitest-environment jsdom

import { describe, expect, it, vi } from "vitest";
import { overviewRefetchMs } from "./useAirhouseMonitor";

vi.mock("@/services/api/airhouseMonitor");

describe("overviewRefetchMs", () => {
  it("stops polling an Airhouse without the monitoring API", () => {
    expect(overviewRefetchMs("legacy")).toBe(false);
  });

  it("polls every 30 seconds otherwise, including before the first answer", () => {
    expect(overviewRefetchMs("v1")).toBe(30_000);
    expect(overviewRefetchMs(null)).toBe(30_000);
    expect(overviewRefetchMs(undefined)).toBe(30_000);
  });
});
