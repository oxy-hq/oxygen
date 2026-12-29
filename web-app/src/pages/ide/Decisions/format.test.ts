import { describe, expect, it } from "vitest";
import type { DecisionRunListItem } from "@/types/decision";
import {
  changedParameters,
  describeChanges,
  describeViolation,
  duration,
  formatSigned,
  hasDetail,
  isSignificant,
  progressLabel,
  progressPercent,
  resultLine
} from "./format";

const run = (over: Partial<DecisionRunListItem>): DecisionRunListItem => ({
  run_id: "r1",
  decision: "reorder",
  app: "inventory",
  environment: "production",
  mode: "optimize",
  status: "done",
  progress: { batches_done: 3, batches_planned: 3 },
  partial_reason: null,
  error: null,
  detail_status: null,
  candidates: 4,
  suggestion: null,
  reach: null,
  queued_at: "2026-11-10T07:46:00Z",
  started_at: null,
  finished_at: null,
  ...over
});

describe("decision run formatting", () => {
  it("names only the parameters a suggestion changes", () => {
    const changes = changedParameters(
      { healthy_days: 180, lead_time_days: 21, region: "CA" },
      { healthy_days: 56, lead_time_days: 25, region: "CA" }
    );
    expect(describeChanges(changes)).toBe("healthy_days 180 → 56 · lead_time_days 21 → 25");
    expect(describeChanges([])).toBe("Keep the live parameters");
  });

  it("reads each status as its own one-line result", () => {
    const suggestion = {
      baseline: { healthy_days: 180 },
      parameters: { healthy_days: 56 },
      vs_baseline: null,
      score: null
    };
    expect(resultLine(run({ suggestion }))).toBe("healthy_days 180 → 56");
    expect(resultLine(run({ status: "partial", suggestion }))).toBe(
      "Partial: healthy_days 180 → 56"
    );
    expect(resultLine(run({ status: "failed", error: "entity FAS-201 under the fit floor" }))).toBe(
      "entity FAS-201 under the fit floor"
    );
    expect(resultLine(run({ reach: "hidden" }))).toMatch(/withheld/i);
    expect(resultLine(run({ mode: "evaluate", candidates: 4 }))).toBe(
      "3 candidates evaluated against live"
    );
  });

  it("never reports progress it does not know", () => {
    expect(progressPercent({ batches_done: 0, batches_planned: null })).toBeNull();
    expect(progressPercent({ batches_done: 1, batches_planned: 4 })).toBe(25);
    expect(progressLabel("queued", { batches_done: 0, batches_planned: null })).toBe(
      "Waiting for a worker"
    );
    expect(progressLabel("running", { batches_done: 2, batches_planned: 5 })).toBe(
      "2 of 5 batches"
    );
  });

  it("signs differences and tests their interval against zero", () => {
    expect(formatSigned(24544.4)).toBe("+24,544");
    expect(formatSigned(-3.25)).toBe("−3.25");
    const tested = (interval: [number, number]) => ({
      metric: "net",
      mean_diff: 1,
      inference: { std_error: 1, t: 1, dof: 9, p_value: 0.1, confidence: 0.95, interval }
    });
    expect(isSignificant(tested([1, 2]))).toBe(true);
    expect(isSignificant(tested([-1, 2]))).toBe(false);
    expect(
      isSignificant({ metric: "net", mean_diff: 1, inference: { withheld: "SinglePair" } })
    ).toBe(false);
  });

  it("reads detail as kept only once it was written", () => {
    expect(hasDetail(null)).toBe(false);
    expect(hasDetail("unavailable: no airhouse")).toBe(false);
    expect(hasDetail("written: 12 rows")).toBe(true);
    expect(duration("2026-11-10T07:46:00Z", "2026-11-10T07:50:12Z")).toBe("4 min 12 s");
  });
});

describe("describeViolation", () => {
  it("gives the value, the bound and the distance", () => {
    expect(describeViolation({ constraint: "p95(lost) <= 1", lhs: 2, rhs: 1, margin: 1 })).toBe(
      "2 against 1 (off by 1)"
    );
  });

  it("says a side that could not be evaluated, not a distance of 0", () => {
    // The server sends `null` for a side with no finite value, and `null` for the
    // margin then; such a constraint counts as broken.
    expect(
      describeViolation({ constraint: "p95(lost) <= 1", lhs: null, rhs: 1, margin: null })
    ).toBe("could not be evaluated (against 1)");
    expect(
      describeViolation({ constraint: "p95(lost) <= x", lhs: 2, rhs: null, margin: null })
    ).toBe("2 against a bound that could not be evaluated");
  });
});
