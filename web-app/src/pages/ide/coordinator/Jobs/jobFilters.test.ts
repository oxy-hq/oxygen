import { describe, expect, it } from "vitest";
import type { Schedule } from "@/types/schedule";
import { DEFAULT_JOB_FILTERS } from "./components/JobsFilterBar";
import { matchesJobFilters, shownSchedules } from "./jobFilters";

const schedule = (over: Partial<Schedule>): Schedule =>
  ({
    id: "s",
    name: "Job",
    target_kind: "workflow",
    target_ref: "automations/job.automation.yml",
    enabled: true,
    last_error: null,
    ...over
  }) as Schedule;

const PREAGG = schedule({
  id: "preagg",
  name: "Pre-aggregation cycle",
  target_kind: "preagg_cycle"
});
const HEALTH = schedule({ id: "health", name: "Health check", target_kind: "health_eval" });
const ROLLUP = schedule({ id: "rollup", name: "Nightly revenue rollup" });

describe("shownSchedules", () => {
  // The Runs page hides pre-aggregation runs until System is on; the catalog does the same
  // with their schedule, so it is not listed (and filtered) as a DAG automation.
  it("hides the pre-aggregation daemon until System is on", () => {
    expect(shownSchedules([PREAGG, HEALTH, ROLLUP], false).map((s) => s.id)).toEqual([
      "health",
      "rollup"
    ]);
    expect(shownSchedules([PREAGG, HEALTH, ROLLUP], true)).toHaveLength(3);
  });
});

describe("matchesJobFilters", () => {
  it("filters by type, state, health and search", () => {
    const f = DEFAULT_JOB_FILTERS;
    expect(matchesJobFilters(ROLLUP, f)).toBe(true);
    expect(matchesJobFilters(ROLLUP, { ...f, type: "agent" })).toBe(false);
    expect(matchesJobFilters(schedule({ enabled: false }), { ...f, state: "enabled" })).toBe(false);
    expect(matchesJobFilters(schedule({ last_error: "boom" }), { ...f, health: "healthy" })).toBe(
      false
    );
    expect(matchesJobFilters(ROLLUP, { ...f, search: "REVENUE" })).toBe(true);
    expect(matchesJobFilters(ROLLUP, { ...f, search: "automations/job" })).toBe(true);
    expect(matchesJobFilters(ROLLUP, { ...f, search: "labor" })).toBe(false);
  });
});
