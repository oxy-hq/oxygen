/** Stores against each other: the value of each, beside the middle or the best of the others. */

import { describe, expect, it, vi } from "vitest";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { sharedWorld, sums } from "./test-model.js";

vi.setConfig(BUSY_MACHINE);

const world = sharedWorld({
  views: {
    store_days: {
      description: "One row per store per day.",
      foreign: { store: "store_id" },
      dimensions: { store_id: "string", day: "date" },
      measures: {
        ...sums("net_sales", "labor_cost", "visit_count"),
        labor_pct: { type: "number", expr: "100.0 * sum(labor_cost) / sum(net_sales)" }
      }
    }
  }
});

interface Peers {
  subjects: Array<{ key: string; value: number; baseline: number; gap: number; peers: string[] }>;
}

const ASKED = {
  entity: "store",
  measure: "store_days.labor_pct",
  time_dimension: "store_days.day",
  period: ["2026-11-01", "2026-11-30"]
};
const ask = (more: object = {}) => world.peers({ ...ASKED, ...more }) as Promise<Peers>;

describe("stores against each other", () => {
  it("have the value of the data model's own question, and the middle of all others beside it", async () => {
    const { subjects } = await ask();
    const [from, to] = ASKED.period;
    const rows = await world.ask("store_days", ["store_id"], ["labor_pct"], {
      filters: [{ field: "store_days.day", op: "in_date_range", from, to }]
    });
    expect(subjects.map(({ key, value }) => [key, value])).toEqual(
      rows.map((row) => [row.store_id, row.labor_pct])
    );
    for (const { key, value, baseline, gap, peers } of subjects) {
      expect(peers).toHaveLength(subjects.length - 1);
      const others = subjects.filter((one) => one.key !== key).map((one) => one.value);
      const below = others.filter((one) => one < baseline).length;
      expect(Math.abs(others.length - 2 * below)).toBeLessThanOrEqual(1);
      expect(gap).toBeCloseTo(value - baseline, 6);
    }
  });

  it("are held against the best of them when that is asked, in whole numbers too", async () => {
    const { subjects } = await ask({ measure: "store_days.visit_count", statistic: "best_peer" });
    const best = Math.max(...subjects.map(({ value }) => value));
    expect(subjects.filter(({ baseline }) => baseline === best)).toHaveLength(subjects.length - 1);
  });

  it("are refused as the platform refuses them", async () => {
    const unknown = { status: 400, code: "invalid_statistic" };
    await expect(ask({ statistic: "mean" })).rejects.toMatchObject(unknown);
    const lost = { status: 400, code: "cohort_not_resolved" };
    await expect(ask({ entity: "supplier" })).rejects.toMatchObject(lost);
  });
});
