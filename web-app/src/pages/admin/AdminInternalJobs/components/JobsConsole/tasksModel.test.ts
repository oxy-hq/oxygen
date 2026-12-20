import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { TaskRow, TaskTreeNode } from "@/services/api/internalJobs";
import {
  attemptsLabel,
  customStatuses,
  DEFAULT_TAB,
  elapsedLabel,
  eventLabel,
  eventTone,
  formatClock,
  formatDurationMs,
  formatDurationSecs,
  isFinishedView,
  oldestWaitingTone,
  selectedIds,
  shortWorker,
  sinceForRequest,
  sinceFromParam,
  statusLabel,
  statusParamForTab,
  tabForStatusParam,
  taskActions,
  taskKind,
  tasksCaption,
  tenantName,
  treeLines,
  waitsUntil
} from "./tasksModel";

const NOW = Date.parse("2026-12-19T10:00:00Z");

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(NOW);
});
afterEach(() => vi.useRealTimers());

const node = (task_id: string, parent_task_id: string | null): TaskTreeNode => ({
  task_id,
  parent_task_id,
  queue_status: "completed",
  task_type: "agent",
  updated_at: "2026-12-19T09:00:00Z"
});

describe("tabs and the status param", () => {
  it("sends the status each tab stands for, and nothing for Live, the default", () => {
    expect(DEFAULT_TAB).toBe("live");
    expect(statusParamForTab("live")).toBeUndefined();
    expect(statusParamForTab("waiting")).toBe("queued");
    expect(statusParamForTab("running")).toBe("claimed");
    expect(statusParamForTab("done")).toBe("completed");
    expect(statusParamForTab("dead")).toBe("dead");
  });

  it("reads a status param back to its tab", () => {
    expect(tabForStatusParam(null)).toBe("live");
    expect(tabForStatusParam("")).toBe("live");
    expect(tabForStatusParam("queued,claimed")).toBe("live");
    expect(tabForStatusParam("claimed,queued")).toBe("live");
    expect(tabForStatusParam("queued")).toBe("waiting");
    expect(tabForStatusParam("completed")).toBe("done");
  });

  it("lights no tab for a list no tab stands for, in any order", () => {
    expect(tabForStatusParam("failed,dead")).toBeNull();
    expect(tabForStatusParam("dead,failed")).toBeNull();
    expect(customStatuses(" failed, dead ,")).toEqual(["failed", "dead"]);
  });

  it("round-trips every tab", () => {
    for (const id of ["live", "waiting", "running", "failed", "dead", "done", "cancelled"] as const)
      expect(tabForStatusParam(statusParamForTab(id))).toBe(id);
  });

  it("words a status like its tab", () => {
    expect(statusLabel("queued")).toBe("Waiting");
    expect(statusLabel("claimed")).toBe("Running");
    expect(statusLabel("mystery")).toBe("mystery");
  });
});

describe("the time window", () => {
  it("knows a finished view from a live or mixed one", () => {
    expect(isFinishedView("failed,dead")).toBe(true);
    expect(isFinishedView("completed")).toBe(true);
    expect(isFinishedView("queued,claimed")).toBe(false);
    expect(isFinishedView("failed,queued")).toBe(false);
    expect(isFinishedView(null)).toBe(false);
  });

  it("reads a since param, the default for anything unknown", () => {
    expect(sinceFromParam("7d")).toBe("7d");
    expect(sinceFromParam("1h")).toBe("1h");
    expect(sinceFromParam("2y")).toBe("24h");
    expect(sinceFromParam(null)).toBe("24h");
  });

  it("sends since only for a finished view and only off the default", () => {
    expect(sinceForRequest("failed", "7d")).toBe("7d");
    expect(sinceForRequest("failed", "30d")).toBe("30d");
    expect(sinceForRequest("failed", "24h")).toBeUndefined();
    expect(sinceForRequest("failed", null)).toBeUndefined();
    expect(sinceForRequest(null, "7d")).toBeUndefined();
    expect(sinceForRequest("queued", "7d")).toBeUndefined();
  });
});

describe("row labels", () => {
  it("names the tenant by workspace name, then id, then system", () => {
    expect(tenantName({ workspace_name: "Acme", workspace_id: "w1" })).toBe("Acme");
    expect(tenantName({ workspace_name: null, workspace_id: "w1" })).toBe("w1");
    expect(tenantName({ workspace_name: null, workspace_id: null })).toBe("system");
  });

  it("names the kind from the run, then the task type", () => {
    expect(taskKind({ source_type: "airway", task_type: "agent" })).toBe("airway");
    expect(taskKind({ source_type: null, task_type: "agent" })).toBe("agent");
    expect(taskKind({ source_type: null, task_type: null })).toBe("?");
  });

  it("adds the retry count only once a retry was spent", () => {
    expect(attemptsLabel({ claim_count: 1, max_claims: 3, retry_attempt: 0 })).toBe("1/3");
    expect(attemptsLabel({ claim_count: 2, max_claims: 3, retry_attempt: 2 })).toBe(
      "2/3 · retry 2"
    );
  });

  it("shortens a pod worker id to its pod", () => {
    expect(shortWorker("local·oxy-worker-6c87bd6bd7-nxhhg·8ee7b1e3")).toBe(
      "oxy-worker-6c87bd6bd7-nxhhg"
    );
    expect(shortWorker("w1")).toBe("w1");
  });
});

describe("waitsUntil", () => {
  const row = (queue_status: string, available_at: string) => ({ queue_status, available_at });

  it("is the available time only for a waiting task that is not yet claimable", () => {
    expect(waitsUntil(row("queued", "2026-12-19T10:05:00Z"), Date.now())).toBe(
      "2026-12-19T10:05:00Z"
    );
    expect(waitsUntil(row("queued", "2026-12-19T09:59:59Z"), Date.now())).toBeNull();
    expect(waitsUntil(row("claimed", "2026-12-19T10:05:00Z"), Date.now())).toBeNull();
  });

  it("reads the pinned clock when none is passed", () => {
    expect(waitsUntil(row("queued", "2026-12-19T10:00:01Z"))).not.toBeNull();
    expect(waitsUntil(row("queued", "2026-12-19T10:00:00Z"))).toBeNull();
  });

  it("draws the time as HH:MM", () => {
    expect(formatClock("2026-12-19T10:05:00Z", "UTC")).toBe("10:05");
    expect(formatClock("2026-12-19T23:07:00Z", "UTC")).toBe("23:07");
  });
});

describe("durations", () => {
  it("steps from ms to s to min to h", () => {
    expect(formatDurationMs(640)).toBe("640 ms");
    expect(formatDurationMs(3_200)).toBe("3.2 s");
    expect(formatDurationMs(41_000)).toBe("41 s");
    expect(formatDurationMs(125_000)).toBe("2 min 5 s");
    expect(formatDurationMs(120_000)).toBe("2 min");
    expect(formatDurationMs(3_900_000)).toBe("1 h 5 min");
    expect(formatDurationMs(7_200_000)).toBe("2 h");
  });

  it("draws a missing span as a dash, never 0", () => {
    expect(formatDurationSecs(null)).toBe("—");
    expect(formatDurationSecs(90)).toBe("1 min 30 s");
    expect(formatDurationSecs(0)).toBe("0 ms");
  });

  it("tones the oldest waiting task at 60 s and 300 s", () => {
    expect(oldestWaitingTone(null)).toBeUndefined();
    expect(oldestWaitingTone(59)).toBeUndefined();
    expect(oldestWaitingTone(60)).toBe("warn");
    expect(oldestWaitingTone(299)).toBe("warn");
    expect(oldestWaitingTone(300)).toBe("danger");
  });
});

describe("transitions", () => {
  it("words each event plainly", () => {
    expect(eventLabel("enqueued")).toBe("Queued");
    expect(eventLabel("claimed")).toBe("Started");
    expect(eventLabel("retry_scheduled")).toBe("Failed, retry scheduled");
    expect(eventLabel("lost_claim")).toBe("Worker stopped responding, requeued");
    expect(eventLabel("released")).toBe("Returned by a worker shutting down");
    expect(eventLabel("revived")).toBe("Re-enqueued by staff");
    expect(eventLabel("dead_lettered")).toBe("Dead-lettered");
  });

  it("colours only what went wrong", () => {
    expect(eventTone("dead_lettered")).toBe("danger");
    expect(eventTone("lost_claim")).toBe("danger");
    expect(eventTone("retry_scheduled")).toBe("warn");
    expect(eventTone("claimed")).toBe("ok");
    expect(eventTone("completed")).toBe("ok");
    expect(eventTone("cancelled")).toBe("muted");
  });

  it("says waited on a claim and ran on leaving one", () => {
    expect(elapsedLabel({ event: "claimed", elapsed_ms: 3_200 })).toBe("waited 3.2 s");
    expect(elapsedLabel({ event: "completed", elapsed_ms: 41_000 })).toBe("ran 41 s");
    expect(elapsedLabel({ event: "retry_scheduled", elapsed_ms: 900 })).toBe("ran 900 ms");
    expect(elapsedLabel({ event: "claimed", elapsed_ms: null })).toBeNull();
  });
});

describe("actions", () => {
  it("offers Stop on live tasks and Re-enqueue/Delete on dead ones only", () => {
    expect(taskActions({ queue_status: "queued" })).toEqual({
      canStop: true,
      canReenqueue: false,
      canDelete: false
    });
    expect(taskActions({ queue_status: "claimed" }).canStop).toBe(true);
    expect(taskActions({ queue_status: "dead" })).toEqual({
      canStop: false,
      canReenqueue: true,
      canDelete: true
    });
    for (const s of ["failed", "completed", "cancelled"])
      expect(taskActions({ queue_status: s })).toEqual({
        canStop: false,
        canReenqueue: false,
        canDelete: false
      });
  });

  it("picks only selected rows still drawn that the action applies to", () => {
    const rows: Pick<TaskRow, "task_id" | "queue_status">[] = [
      { task_id: "a", queue_status: "queued" },
      { task_id: "b", queue_status: "dead" },
      { task_id: "c", queue_status: "claimed" },
      { task_id: "d", queue_status: "claimed" }
    ];
    const selected = new Set(["a", "b", "c", "gone"]);
    expect(selectedIds(rows, selected, (a) => a.canStop)).toEqual(["a", "c"]);
    expect(selectedIds(rows, selected, (a) => a.canDelete)).toEqual(["b"]);
  });
});

describe("treeLines", () => {
  it("indents children under their parent, root first, and marks the current task", () => {
    const lines = treeLines(
      [node("root", null), node("a", "root"), node("a1", "a"), node("b", "root")],
      "a1"
    );
    expect(lines.map((l) => [l.node.task_id, l.depth, l.current])).toEqual([
      ["root", 0, false],
      ["a", 1, false],
      ["a1", 2, true],
      ["b", 1, false]
    ]);
  });

  it("draws a node whose parent was cut at the top level", () => {
    const lines = treeLines([node("x", "missing")], "x");
    expect(lines.map((l) => [l.node.task_id, l.depth])).toEqual([["x", 0]]);
  });
});

describe("tasksCaption", () => {
  it("counts the loaded rows against the server's total", () => {
    expect(tasksCaption(50, 1836)).toBe("50 of 1,836 tasks");
    expect(tasksCaption(12, 12)).toBe("12 tasks");
    expect(tasksCaption(1, 1)).toBe("1 task");
    expect(tasksCaption(50, null)).toBe("50 tasks");
    expect(tasksCaption(0, 0)).toBe("0 tasks");
  });

  it("says 10,000+ once the total passes the server's cap", () => {
    expect(tasksCaption(50, 10_000)).toBe("50 of 10,000 tasks");
    expect(tasksCaption(50, 10_001)).toBe("50 of 10,000+ tasks");
  });
});
