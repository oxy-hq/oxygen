import { describe, expect, it } from "vitest";
import type { KindLatency } from "@/services/api/internalJobs";
import { percentileLabel, sortKinds } from "./kindLatencyModel";

const kind = (over: Partial<KindLatency>): KindLatency => ({
  kind: "k",
  queued: 0,
  running: 0,
  oldest_queued_secs: null,
  started: 0,
  wait_p50_ms: null,
  wait_p95_ms: null,
  finished: 0,
  failed: 0,
  run_p50_ms: null,
  run_p95_ms: null,
  ...over
});

describe("sortKinds", () => {
  it("puts the longest-waiting kind first, then the one with most waiting", () => {
    const sorted = sortKinds([
      kind({ kind: "idle" }),
      kind({ kind: "busy", queued: 40, oldest_queued_secs: 5 }),
      kind({ kind: "stuck", queued: 2, oldest_queued_secs: 900 }),
      kind({ kind: "deep", queued: 90, oldest_queued_secs: 5 })
    ]);
    expect(sorted.map((k) => k.kind)).toEqual(["stuck", "deep", "busy", "idle"]);
  });

  it("ranks a kind that has waited 0 s above one with nothing waiting", () => {
    const sorted = sortKinds([
      kind({ kind: "none" }),
      kind({ kind: "fresh", queued: 1, oldest_queued_secs: 0 })
    ]);
    expect(sorted.map((k) => k.kind)).toEqual(["fresh", "none"]);
  });

  it("breaks a full tie by name and leaves its input alone", () => {
    const input = [kind({ kind: "b" }), kind({ kind: "a" })];
    expect(sortKinds(input).map((k) => k.kind)).toEqual(["a", "b"]);
    expect(input.map((k) => k.kind)).toEqual(["b", "a"]);
  });
});

describe("percentileLabel", () => {
  it("draws no measurement as a dash, never 0", () => {
    expect(percentileLabel(null)).toBe("—");
    expect(percentileLabel(0)).toBe("0 ms");
    expect(percentileLabel(3_200)).toBe("3.2 s");
  });
});
