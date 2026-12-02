import { describe, expect, it } from "vitest";
import { axesOf, stepSeries } from "./stepSeries";

const row = (entity: string, field: string, t: number, p50: number, candidate = 1) => ({
  candidate,
  entity,
  t,
  field,
  quantiles: { p05: p50 - 1, p50, p95: p50 + 1 }
});

describe("stepSeries", () => {
  it("orders steps and lines the live p50 up by step", () => {
    const rows = [row("a", "stock", 2, 12), row("a", "stock", 0, 10), row("b", "stock", 0, 99)];
    const live = [row("a", "stock", 0, 5, 0), row("a", "orders", 2, 7, 0)];
    const s = stepSeries(rows, live, "a", "stock");
    expect(s.steps).toEqual([0, 2]);
    expect(s.p50).toEqual([10, 12]);
    expect(s.p05).toEqual([9, 11]);
    expect(s.p95).toEqual([11, 13]);
    // Live kept step 0 of this field only.
    expect(s.live).toEqual([5, null]);
  });

  it("lists the axes sorted, once each", () => {
    const rows = [row("b", "stock", 0, 1), row("a", "orders", 0, 1), row("a", "stock", 1, 1)];
    expect(axesOf(rows)).toEqual({ entities: ["a", "b"], fields: ["orders", "stock"] });
  });
});
