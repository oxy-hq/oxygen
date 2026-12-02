import { describe, expect, it } from "vitest";
import type { DecisionPrediction } from "@/types/experiment";
import { definitionFixture } from "../../fixtures";
import { toFormValues } from "./designForm";
import { toConfig } from "./toConfig";

const decision: DecisionPrediction = {
  name: "ads_replenishment",
  run_id: "907110fc",
  candidate: 1,
  metric: "profit",
  predicted: 38,
  predicted_low: 12,
  predicted_high: 61,
  parameters: { cover_days: { from: 21, to: 28 }, mode: { from: "off", to: "on" } }
};

describe("outcome.decision in the design form", () => {
  it("round-trips the linked decision's frozen prediction", () => {
    const values = toFormValues({
      ...definitionFixture,
      outcome: { ...definitionFixture.outcome, decision }
    });
    expect(values.decision).toEqual(decision);
    expect(toConfig(values).config.outcome?.decision).toEqual(decision);
  });

  it("sends no decision for a design that has none", () => {
    const values = toFormValues(definitionFixture);
    expect(values.decision).toBeNull();
    expect(toConfig(values).config.outcome).not.toHaveProperty("decision");
  });

  it("drops a malformed decision rather than sending it on", () => {
    const values = toFormValues({
      ...definitionFixture,
      outcome: {
        ...definitionFixture.outcome,
        decision: { name: "d" } as unknown as DecisionPrediction
      }
    });
    expect(values.decision).toBeNull();
  });

  it("keeps only the well-formed parameter moves", () => {
    const values = toFormValues({
      ...definitionFixture,
      outcome: {
        ...definitionFixture.outcome,
        decision: {
          ...decision,
          parameters: { cover_days: { from: 21, to: 28 }, bad: { from: null, to: 1 } }
        } as unknown as DecisionPrediction
      }
    });
    expect(values.decision?.parameters).toEqual({ cover_days: { from: 21, to: 28 } });
  });
});
