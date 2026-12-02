import { describe, expect, it } from "vitest";
import type { DecisionSearchEntry } from "@/types/decision";
import type { SearchTrace } from "../../../../search";
import {
  buildSearchGraph,
  type CandidateData,
  type GroupData,
  HEADER_HEIGHT,
  rowHeight,
  trackedIds
} from "./layout";

const entry = (candidate: number, kept: boolean, ordinal: number | null = null) =>
  ({
    candidate,
    ordinal,
    role: ordinal === 0 ? "baseline" : ordinal === null ? null : "top",
    parameters: { q: candidate },
    score: { value: 100 - candidate, feasible: true, violations: [] },
    scenarios_scored: 10,
    kept
  }) satisfies DecisionSearchEntry;

// 6 on 10 scenarios → kept 3 (with live) → top 1 of 3 on 20.
const trace: SearchTrace = {
  method: "halving",
  scenarios: 20,
  top_k: 1,
  finished: true,
  rounds: [
    {
      scenarios: 10,
      complete: true,
      entries: [
        entry(3, true),
        entry(5, true),
        entry(0, true, 0),
        entry(1, false),
        entry(2, false),
        entry(4, false)
      ]
    },
    {
      scenarios: 20,
      complete: true,
      entries: [entry(3, true, 1), entry(0, false, 0), entry(5, false)]
    }
  ]
};

const byId = (g: ReturnType<typeof buildSearchGraph>, id: string) => {
  const n = g.nodes.find((x) => x.id === id);
  if (!n) throw new Error(`no node ${id}`);
  return n;
};

describe("buildSearchGraph", () => {
  it("draws the last round's candidates in every round, by rank, and counts the rest", () => {
    const g = buildSearchGraph(trace, { checked: 40, pickOrdinal: 1 });
    expect([...trackedIds(trace)]).toEqual([3, 0, 5]);
    // Round 1: 3, 5, live by rank, then 3 cut grouped.
    const first = g.nodes.filter((n) => n.position.x === 0);
    expect(first.map((n) => n.id)).toEqual(["r-0", "c-0-3", "c-0-5", "c-0-0", "g-cut-0"]);
    expect((byId(g, "g-cut-0").data as GroupData).count).toBe(3);
    expect((byId(g, "c-0-0").data as CandidateData).rank).toBe(3);
    // Rows go down by rank inside a column.
    expect(byId(g, "c-0-3").position.y).toBeLessThan(byId(g, "c-0-5").position.y);
    expect(g.height).toBe(HEADER_HEIGHT + 4 * rowHeight(1));
  });

  it("links each candidate to itself in the next round, and the top to the check", () => {
    const g = buildSearchGraph(trace, { checked: 40, pickOrdinal: 1 });
    const links = g.edges.map((e) => `${e.source}>${e.target}`);
    expect(links).toEqual(
      expect.arrayContaining(["c-0-3>c-1-3", "c-0-0>c-1-0", "c-0-5>c-1-5", "c-1-3>check"])
    );
    expect(links).not.toContain("c-1-5>check");
    expect((byId(g, "c-1-3").data as CandidateData).pick).toBe(true);
    expect((byId(g, "c-0-3").data as CandidateData).pick).toBe(true);
  });

  it("leaves the check out of a search that stopped", () => {
    const g = buildSearchGraph({ ...trace, finished: false }, { checked: 40 });
    expect(g.nodes.some((n) => n.id === "check")).toBe(false);
  });

  it("draws only the stored candidates of a large last round", () => {
    const entries = Array.from({ length: 30 }, (_, i) =>
      entry(i, i < 2, i === 0 ? 0 : i === 1 ? 1 : null)
    );
    const grid: SearchTrace = {
      ...trace,
      method: "grid",
      rounds: [{ scenarios: 20, complete: true, entries }]
    };
    const g = buildSearchGraph(grid);
    expect([...trackedIds(grid)]).toEqual([0, 1]);
    expect((byId(g, "g-cut-0").data as GroupData).count).toBe(28);
    expect(g.nodes.some((n) => n.id === "g-kept-0")).toBe(false);
  });

  it("carries the untracked survivors from round to round", () => {
    const wide: SearchTrace = {
      ...trace,
      rounds: [
        {
          scenarios: 10,
          complete: true,
          entries: Array.from({ length: 30 }, (_, i) => entry(i, i < 15, i === 0 ? 0 : null))
        },
        {
          scenarios: 20,
          complete: true,
          entries: Array.from({ length: 15 }, (_, i) => entry(i, i < 1, i === 0 ? 0 : null))
        }
      ]
    };
    const g = buildSearchGraph(wide);
    const links = g.edges.map((e) => `${e.source}>${e.target}`);
    expect(links).toContain("g-kept-0>g-cut-1");
  });
});
