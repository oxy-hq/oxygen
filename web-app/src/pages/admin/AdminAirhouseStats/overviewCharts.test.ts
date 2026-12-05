import { describe, expect, it } from "vitest";
import type { SeriesPoint } from "@/services/api/airhouseMonitor";
import {
  formatLogMs,
  latencyAxisMax,
  latencyLayers,
  queriesLayers,
  toLogMs
} from "./overviewCharts";

const point = (over: Partial<SeriesPoint>): SeriesPoint => ({
  t: "2026-12-04T13:48:00Z",
  queries: 0,
  failed: 0,
  timed_out: 0,
  rejected: 0,
  p50_ms: null,
  p95_ms: null,
  active_max: 0,
  write_lock_wait_max_ms: null,
  ...over
});

describe("the latency axis", () => {
  it("plots the power of ten, so a timeout does not flatten ordinary minutes", () => {
    expect(toLogMs(1)).toBe(0);
    expect(toLogMs(100)).toBe(2);
    expect(toLogMs(30_000)).toBeCloseTo(4.477, 3);
    // 25 ms is a third of the way up a 1 ms to 10 s axis, not 0.25% of it.
    expect((toLogMs(25) ?? 0) / 4).toBeGreaterThan(0.3);
  });

  it("keeps a minute with no queries a gap, and anything under 1 ms on the bottom line", () => {
    expect(toLogMs(null)).toBeNull();
    expect(toLogMs(0)).toBe(0);
    expect(latencyLayers([point({ p95_ms: null, p50_ms: null })])[0].values).toEqual([null]);
  });

  it("reads a plotted value back as a time", () => {
    expect(formatLogMs(0)).toBe("1 ms");
    expect(formatLogMs(2)).toBe("100 ms");
    expect(formatLogMs(4)).toBe("10.0 s");
    expect(formatLogMs(toLogMs(250) ?? 0)).toBe("250 ms");
  });

  it("tops out at 100 ms, 10 s, or past that, whichever first covers the slowest minute", () => {
    expect(latencyAxisMax([])).toBe(2);
    expect(latencyAxisMax([point({ p95_ms: 25, p50_ms: 1 })])).toBe(2);
    expect(latencyAxisMax([point({ p95_ms: 500 })])).toBe(4);
    expect(latencyAxisMax([point({ p95_ms: 10_000 })])).toBe(4);
    expect(latencyAxisMax([point({ p95_ms: 30_002 })])).toBe(6);
  });
});

describe("queriesLayers", () => {
  it("draws what failed or timed out on top of what did not", () => {
    const [ok, bad] = queriesLayers([point({ queries: 10, failed: 2, timed_out: 1 })]);
    expect(ok.values).toEqual([7]);
    expect(bad.values).toEqual([3]);
  });
});
