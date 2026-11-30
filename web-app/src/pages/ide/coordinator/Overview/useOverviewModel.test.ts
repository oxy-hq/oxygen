// @vitest-environment jsdom

import { cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { RunHistoryEntry, RunHistoryResponse } from "@/services/api/coordinator";
import type { Schedule } from "@/types/schedule";
import { useOverviewModel } from "./useOverviewModel";

// The query hooks are the seam: what this file is about is which expected slots
// the Overview calls missing given what the backend answered, not React Query.
const data = vi.hoisted(() => ({
  schedules: [] as unknown[],
  history: { runs: [], total: 0 } as unknown,
  active: { runs: [], total: 0 } as unknown
}));
vi.mock("@/hooks/api/schedules/useSchedules", () => ({
  useSchedules: () => ({ data: data.schedules, refetch: vi.fn() })
}));
vi.mock("@/hooks/api/coordinator/useRunHistory", () => ({
  default: () => ({ data: data.history, isPending: false, error: null, refetch: vi.fn() })
}));
vi.mock("@/hooks/api/coordinator/useActiveRuns", () => ({
  default: () => ({ data: data.active, refetch: vi.fn() })
}));

const MIN = 60_000;
const HOUR = 60 * MIN;
// 14:43 UTC: a minute the real health check's phase (it fires at :X9:11) is not on.
const NOW = Date.UTC(2026, 10, 29, 14, 43, 20);

const schedule = (over: Partial<Schedule>): Schedule => ({
  id: "s",
  project_id: null,
  branch_id: null,
  name: "Job",
  target_kind: "workflow",
  target_ref: "ref",
  question: null,
  variables: null,
  cron_expr: "0 * * * *",
  timezone: "UTC",
  enabled: true,
  next_run_at: new Date(NOW + HOUR).toISOString(),
  last_fired_at: null,
  last_run_id: null,
  last_error: null,
  missed_runs: 0,
  last_missed_at: null,
  created_at: new Date(NOW - 30 * 24 * HOUR).toISOString(),
  updated_at: new Date(NOW).toISOString(),
  ...over
});

const run = (scheduleId: string, atMs: number, source = "workflow"): RunHistoryEntry => ({
  run_id: `${scheduleId}-${atMs}`,
  status: "done",
  question: "q",
  agent_id: "",
  source_type: source,
  attempt: 1,
  schedule_id: scheduleId,
  trigger: "scheduled",
  created_at: new Date(atMs).toISOString(),
  updated_at: new Date(atMs + 600).toISOString()
});

const page = (runs: RunHistoryEntry[], total = runs.length): RunHistoryResponse => ({
  runs: [...runs].sort((a, b) => Date.parse(b.created_at) - Date.parse(a.created_at)),
  total
});

/** The real workspace's two system jobs, as `GET /agentic-schedules` answers them. */
const HEALTH = schedule({
  id: "health",
  name: "Health check",
  target_kind: "health_eval",
  cron_expr: "@interval:600",
  created_at: new Date(NOW - 6 * 24 * HOUR).toISOString()
});
const PREAGG = schedule({
  id: "preagg",
  name: "Pre-aggregation cycle",
  target_kind: "preagg_cycle",
  cron_expr: "@interval:600",
  created_at: new Date(NOW - 6 * 24 * HOUR).toISOString()
});

/** A health check every 10 minutes at :X9:11 back to `sinceMs`, skipping `gap`. */
const healthRuns = (sinceMs: number, gap: [number, number] = [0, 0]) => {
  const out: RunHistoryEntry[] = [];
  for (let t = Date.UTC(2026, 10, 29, 14, 39, 11); t >= sinceMs; t -= 10 * MIN) {
    if (t > gap[0] && t < gap[1]) continue;
    out.push(run("health", t, "health_eval_workspace"));
  }
  return out;
};

const missing = (range: "1h" | "24h" | "7d") =>
  renderHook(() => useOverviewModel(range, "all")).result.current.missingSlots;

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(NOW);
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("useOverviewModel missing slots", () => {
  // Pre-aggregation runs are system runs the feed hides; the health check fires
  // 600s after its last fire, on no wall-clock grid. Both on cadence, both silent.
  it("calls nothing missing for the two system jobs firing on cadence", () => {
    data.schedules = [HEALTH, PREAGG];
    data.history = page(healthRuns(NOW - 33 * HOUR), 681);
    data.active = { runs: [], total: 0 };
    expect(missing("1h")).toEqual([]);
    expect(missing("24h")).toEqual([]);
  });

  it("marks each interval the health check let pass without a run, in the monitor lane", () => {
    const gapFrom = Date.UTC(2026, 10, 29, 10, 9, 11);
    data.schedules = [HEALTH];
    // Down from 10:09:11 to 10:44:11: the 10:19, 10:29 and 10:39 fires never happened.
    data.history = page(healthRuns(NOW - 20 * HOUR, [gapFrom, gapFrom + 35 * MIN]), 681);
    data.active = { runs: [], total: 0 };
    const slots = missing("24h");
    expect(slots.map((s) => new Date(s.atMs).toISOString())).toEqual([
      "2026-11-29T10:19:11.000Z",
      "2026-11-29T10:29:11.000Z",
      "2026-11-29T10:39:11.000Z"
    ]);
    expect(new Set(slots.map((s) => s.jobType))).toEqual(new Set(["monitor"]));
  });

  // The page holds the newest 200 runs of 681. On 7d, an hourly slot older than
  // the oldest of them may well have a run — the page just did not fetch it.
  it("does not call a slot older than the fetched page missing", () => {
    const hourly = schedule({ id: "hourly" });
    const top = Math.floor(NOW / HOUR) * HOUR;
    const runs = Array.from({ length: 48 }, (_, i) => run("hourly", top - i * HOUR + 4_000));
    data.schedules = [hourly];
    data.history = page(
      runs.filter((r) => r.created_at !== new Date(top - 5 * HOUR + 4_000).toISOString()),
      681
    );
    data.active = { runs: [], total: 0 };
    expect(missing("7d").map((s) => s.atMs)).toEqual([top - 5 * HOUR]);
  });

  it("does not call a slot from before the schedule existed missing", () => {
    const top = Math.floor(NOW / HOUR) * HOUR;
    data.schedules = [
      schedule({ id: "new", created_at: new Date(top - 2 * HOUR - MIN).toISOString() })
    ];
    data.history = page([]);
    data.active = { runs: [], total: 0 };
    expect(missing("24h").map((s) => s.atMs)).toEqual([top - 2 * HOUR, top - HOUR, top]);
  });
});

describe("useOverviewModel active jobs", () => {
  // The Overview never fetches system daemon runs, so it does not count their schedule
  // as one of the workspace's jobs either; the health check is a job like any other.
  it("leaves the pre-aggregation daemon out of the active-job count", () => {
    data.schedules = [HEALTH, PREAGG, schedule({ id: "hourly" })];
    data.history = page([]);
    data.active = { runs: [], total: 0 };
    const all = renderHook(() => useOverviewModel("24h", "all")).result.current.metrics;
    const dag = renderHook(() => useOverviewModel("24h", "dag")).result.current.metrics;
    expect(all.activeJobs).toBe(2);
    expect(dag.activeJobs).toBe(1);
  });
});
