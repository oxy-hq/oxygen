import { describe, expect, it } from "vitest";
import type { DecisionSearchEntry } from "@/types/decision";
import { journeyOf, parameterLabel, roundLine, type SearchTrace, searchIdOf } from "./search";

const entry = (candidate: number, kept: boolean, ordinal: number | null = null) =>
  ({
    candidate,
    ordinal,
    role: null,
    parameters: { q: candidate },
    score: { value: candidate, feasible: true, violations: [] },
    scenarios_scored: 20,
    kept
  }) satisfies DecisionSearchEntry;

const trace: SearchTrace = {
  method: "halving",
  scenarios: 40,
  top_k: 1,
  finished: true,
  rounds: [
    {
      scenarios: 20,
      complete: true,
      entries: [entry(3, true), entry(0, true, 0), entry(1, false), entry(2, false)]
    },
    { scenarios: 40, complete: true, entries: [entry(3, true, 1), entry(0, false, 0)] }
  ]
};

describe("decision search trace", () => {
  it("phrases each round", () => {
    expect(roundLine(trace.rounds[0], false)).toBe("4 candidates on 20 scenarios → kept 2");
    expect(roundLine(trace.rounds[1], true)).toBe("2 candidates on 40 scenarios → top 1");
    expect(roundLine({ ...trace.rounds[1], complete: false }, true)).toBe(
      "2 candidates on 40 scenarios, stopped part way"
    );
  });

  it("follows one candidate through the rounds", () => {
    expect(journeyOf(trace, 3)).toEqual([
      { round: 1, scenarios: 20, rank: 1, of: 4, kept: true, last: false },
      { round: 2, scenarios: 40, rank: 1, of: 2, kept: true, last: true }
    ]);
    expect(journeyOf(trace, 2)).toEqual([
      { round: 1, scenarios: 20, rank: 4, of: 4, kept: false, last: false }
    ]);
  });

  it("maps a stored candidate to the search's id", () => {
    expect(searchIdOf(trace, 1)).toBe(3);
    expect(searchIdOf(trace, 7)).toBeNull();
    expect(parameterLabel({ q: 8, on: true })).toBe("q=8, on=true");
  });
});
