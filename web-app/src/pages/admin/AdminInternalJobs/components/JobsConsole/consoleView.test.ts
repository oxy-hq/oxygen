import { describe, expect, it } from "vitest";
import type { QueueRow } from "@/services/api/internalJobs";
import { drawnDeadIds, listCaption, viewCounts, visibleRows } from "./consoleView";

const row = (over: Partial<QueueRow>): QueueRow => ({
  task_id: "t",
  run_id: "r",
  queue_status: "failed",
  worker_id: null,
  claim_count: 1,
  max_claims: 3,
  last_heartbeat: null,
  claimed_at: null,
  created_at: "2026-12-02T11:00:00Z",
  updated_at: "2026-12-02T11:00:00Z",
  task_type: "custom",
  spec: null,
  workspace_id: null,
  workspace_name: null,
  org_id: null,
  org_name: null,
  run_status: "failed",
  run_error_message: null,
  originating_user_email: null,
  ...over
});

const rows = [
  row({ task_id: "a", workspace_name: "Acme", queue_status: "failed" }),
  row({ task_id: "b", workspace_name: "Acme", queue_status: "dead" }),
  row({ task_id: "c", workspace_name: "Globex", queue_status: "failed" }),
  row({ task_id: "d", run_error_message: "acme timeout", queue_status: "failed" })
];

describe("viewCounts", () => {
  // Prod read "All 200 / Failed 200" whatever the search box held.
  it("counts each tab among the rows the search matches", () => {
    expect(viewCounts(rows, "")).toEqual({ all: 4, failed: 3, dead: 1 });
    expect(viewCounts(rows, "acme")).toEqual({ all: 3, failed: 2, dead: 1 });
    expect(viewCounts(rows, "globex")).toEqual({ all: 1, failed: 1, dead: 0 });
  });

  it("agrees with what each tab shows", () => {
    for (const q of ["", "acme", "globex", "nothing"])
      for (const f of ["all", "failed", "dead"] as const)
        expect(visibleRows(rows, f, q)).toHaveLength(viewCounts(rows, q)[f]);
  });
});

describe("listCaption", () => {
  it("says a short page is everything retained", () => {
    expect(listCaption(37, 200, 37)).toBe("All 37 retained");
    expect(listCaption(1, 200, null)).toBe("1 retained");
  });

  it("says a full page is the latest N, of the queue's count once it answered", () => {
    expect(listCaption(200, 200, 1836)).toBe("Latest 200 of 1,836 retained");
    expect(listCaption(200, 200, null)).toBe("Latest 200");
    // Counted a moment apart, the queue can read fewer than the page: never "200 of 190".
    expect(listCaption(200, 200, 190)).toBe("Latest 200");
  });
});

describe("drawnDeadIds", () => {
  // F1 on #4887: with 50 rows drawn, "Select all dead" picked all 200 and a bulk delete
  // took dead jobs below the fold that nobody had seen.
  it("selects only the dead jobs among the rows drawn", () => {
    const many = Array.from({ length: 120 }, (_, i) =>
      row({ task_id: `t${i}`, queue_status: i % 2 ? "dead" : "failed" })
    );
    const ids = drawnDeadIds(many, 50);
    expect(ids).toHaveLength(25);
    expect(ids.every((id) => Number(id.slice(1)) < 50)).toBe(true);
    expect(drawnDeadIds(many, 120)).toHaveLength(60);
  });
});
