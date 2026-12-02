import { describe, expect, it } from "vitest";
import type { DecisionCandidate, DecisionRunView, MetricDiff } from "@/types/decision";
import type { ExperimentListItem } from "@/types/experiment";
import {
  conversionLine,
  countsOf,
  decisionPrediction,
  experimentNameFor,
  liveTestsOf,
  perUnitPeriod,
  prefillFor
} from "./livePrediction";

const diff: MetricDiff = {
  metric: "profit",
  mean_diff: 42560,
  inference: {
    std_error: 1,
    t: 1,
    dof: 1,
    p_value: 0.01,
    confidence: 0.95,
    interval: [13440, 68320]
  }
};
const run = { run_id: "907110fc", decision: "ads_replenishment" } as DecisionRunView["run"];
const baseline = {
  ordinal: 0,
  parameters: { cover_days: 21, spend_scale: 1, region: "all" }
} as unknown as DecisionCandidate;
const best = {
  ordinal: 3,
  parameters: { cover_days: 28, spend_scale: 0.85, region: "all", new_flag: true },
  vs_baseline: [diff]
} as unknown as DecisionCandidate;

describe("perUnitPeriod", () => {
  it("divides the total and its interval by units × periods", () => {
    expect(perUnitPeriod(diff, 40, 28)).toEqual({ predicted: 38, low: 12, high: 61 });
  });

  it("refuses a zero, negative or unparsed count", () => {
    expect(perUnitPeriod(diff, 0, 28)).toBeNull();
    expect(perUnitPeriod(diff, -1, 28)).toBeNull();
    expect(perUnitPeriod(diff, Number(""), 28)).toBeNull();
    expect(perUnitPeriod(diff, Number.NaN, 28)).toBeNull();
  });

  it("keeps the point and drops a withheld interval", () => {
    const w: MetricDiff = { ...diff, inference: { withheld: "too few pairs" } };
    expect(perUnitPeriod(w, 40, 28)).toEqual({ predicted: 38, low: null, high: null });
  });
});

describe("countsOf", () => {
  const span = { entities: 40, entity_key: "sku", periods: 28, step: "day" as const };
  const withSpan = (s: DecisionRunView["run"]["span"]) => ({ ...run, span: s });

  it("reads the entities and horizon the run simulated", () => {
    expect(countsOf(withSpan(span))).toEqual({
      units: 40,
      periods: 28,
      unit: "sku",
      period: "day"
    });
  });

  it("names an entity key the way people say it", () => {
    expect(countsOf(withSpan({ ...span, entity_key: "store_id" }))?.unit).toBe("store");
    expect(countsOf(withSpan({ ...span, entity_key: "product_family" }))?.unit).toBe(
      "product family"
    );
    expect(countsOf(withSpan({ ...span, entity_key: "bmg_skus.sku" }))?.unit).toBe("sku");
  });

  it("is unknown for an older run, a withheld count or an empty one", () => {
    expect(countsOf(run)).toBeNull();
    expect(countsOf(withSpan(null))).toBeNull();
    expect(countsOf(withSpan({ ...span, entities: null }))).toBeNull();
    expect(countsOf(withSpan({ ...span, entities: 0 }))).toBeNull();
  });
});

describe("conversionLine", () => {
  it("shows the total, what it spans and the per unit-period figure", () => {
    expect(conversionLine(diff, { units: 40, periods: 28, unit: "sku", period: "day" })).toBe(
      "+42,560 over 40 skus × 28 days = +38 per sku-day"
    );
  });

  it("pluralizes a family and keeps a single count singular", () => {
    expect(conversionLine(diff, { units: 1, periods: 7, unit: "family", period: "week" })).toBe(
      "+42,560 over 1 family × 7 weeks = +6,080 per family-week"
    );
    expect(conversionLine(diff, { units: 40, periods: 28, unit: "family", period: "day" })).toBe(
      "+42,560 over 40 families × 28 days = +38 per family-day"
    );
  });

  it("falls back to units and periods when they are not named", () => {
    expect(conversionLine(diff, { units: 40, periods: 28 })).toBe(
      "+42,560 over 40 units × 28 periods = +38 per unit-period"
    );
  });

  it("is nothing without usable counts", () => {
    expect(conversionLine(diff, { units: 0, periods: 28 })).toBeNull();
  });
});

describe("decisionPrediction", () => {
  it("names the decision, run, candidate and metric it froze", () => {
    expect(decisionPrediction({ run, baseline, best }, diff, { units: 40, periods: 28 })).toEqual({
      name: "ads_replenishment",
      run_id: "907110fc",
      candidate: 3,
      metric: "profit",
      predicted: 38,
      predicted_low: 12,
      predicted_high: 61,
      // Unchanged `region` is left out; `new_flag` has no live value to turn back to.
      parameters: {
        cover_days: { from: 21, to: 28 },
        spend_scale: { from: 1, to: 0.85 }
      }
    });
  });

  it("never tests the baseline", () => {
    expect(
      decisionPrediction({ run, baseline, best: { ...best, ordinal: 0 } }, diff, {
        units: 40,
        periods: 28
      })
    ).toBeNull();
  });
});

describe("experimentNameFor", () => {
  it("makes a lowercase snake name", () => {
    expect(experimentNameFor("Ads × Replenishment", 3)).toBe("ads_replenishment_candidate_3_live");
  });
});

describe("liveTestsOf", () => {
  it("keeps only the experiments linked to this decision", () => {
    const item = (name: string, decision?: string) =>
      ({
        name,
        definition: { outcome: decision ? { decision: { name: decision } } : {} }
      }) as unknown as ExperimentListItem;
    const got = liveTestsOf(
      [item("a", "ads_replenishment"), item("b", "other"), item("c")],
      "ads_replenishment"
    );
    expect(got.map((e) => e.name)).toEqual(["a"]);
  });
});

describe("prefillFor", () => {
  const prediction = (predicted: number) => ({
    name: "ads_replenishment",
    run_id: "907110fc",
    candidate: 1,
    metric: "ad_cost",
    predicted
  });

  it("says raises and expects an increase for a positive prediction", () => {
    const p = prefillFor(prediction(5.535));
    expect(p.hypothesis).toBe(
      "Candidate 1 of decision ads_replenishment raises ad_cost by about 5.54 per unit-period."
    );
    expect(p.direction).toBe("increase");
    expect(p.experiment).toBe("ads_replenishment_candidate_1_live");
  });

  it("names the unit-period when the run knows it", () => {
    expect(prefillFor(prediction(5.535), "sku-day").hypothesis).toBe(
      "Candidate 1 of decision ads_replenishment raises ad_cost by about 5.54 per sku-day."
    );
  });

  it("says lowers by the magnitude and expects a decrease for a negative one", () => {
    const p = prefillFor(prediction(-5.535));
    expect(p.hypothesis).toBe(
      "Candidate 1 of decision ads_replenishment lowers ad_cost by about 5.54 per unit-period."
    );
    expect(p.direction).toBe("decrease");
  });
});
