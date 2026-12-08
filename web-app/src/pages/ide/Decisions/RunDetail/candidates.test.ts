import { describe, expect, it } from "vitest";
import type { DecisionScore } from "@/types/decision";
import { holdoutBreaks } from "./candidates";

const inSample: DecisionScore = { value: 0.9, feasible: true, violations: [] };
const broken = { constraint: "stockout_rate", lhs: 0.07, rhs: 0.05, margin: -0.02 };

describe("holdoutBreaks", () => {
  it("lists the holdout's violations of a candidate demoted on the holdout", () => {
    const score: DecisionScore = {
      ...inSample,
      holdout: { value: 0.5, feasible: false, violations: [broken] },
      holdout_infeasible: true
    };
    expect(holdoutBreaks(score)).toEqual([broken]);
  });

  it("is empty when the holdout kept the candidate feasible", () => {
    const score: DecisionScore = {
      ...inSample,
      holdout: { value: 0.8, feasible: true, violations: [] },
      holdout_infeasible: false
    };
    expect(holdoutBreaks(score)).toEqual([]);
  });

  it("is empty for an old run's score, which has neither key, and for a withheld score", () => {
    expect(holdoutBreaks(inSample)).toEqual([]);
    expect(holdoutBreaks({ ...inSample, holdout: null })).toEqual([]);
    expect(holdoutBreaks(null)).toEqual([]);
  });

  it("is empty when the flag is set but the holdout score is missing", () => {
    expect(holdoutBreaks({ ...inSample, holdout: null, holdout_infeasible: true })).toEqual([]);
  });
});
