import { describe, expect, it } from "vitest";
import type { FailureGroup, QueueRow } from "@/services/api/internalJobs";
import {
  causeId,
  causeLabel,
  causesFrom,
  causesHref,
  causesInOrder,
  causesPath,
  causesSentence,
  causesSummary,
  causeTone,
  jobsForCause,
  maskError
} from "./failureCauses";
import fixtures from "./failureSignatures.fixtures.json";

const NOW = new Date("2026-12-02T12:00:00Z").getTime();

const group = (over: Partial<FailureGroup> = {}): FailureGroup => ({
  task_type: "custom",
  workspace_id: "w-demo",
  workspace_name: "Demo",
  org_id: "o-1",
  org_name: "Local",
  signature: "# of # rollups failed",
  latest_error: "27 of 30 rollups failed",
  occurrences: 10,
  dead: 0,
  first_seen: "2026-11-25T00:00:00Z",
  last_seen: "2026-12-02T11:00:00Z",
  latest_task_id: "t-1",
  ...over
});

const job = (over: Partial<QueueRow> = {}): QueueRow => ({
  task_id: "t-1",
  run_id: "r-1",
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
  workspace_id: "w-demo",
  workspace_name: "Demo",
  org_id: "o-1",
  org_name: "Local",
  run_status: "failed",
  run_error_message: "27 of 30 rollups failed",
  originating_user_email: null,
  ...over
});

describe("maskError", () => {
  // The same list the Rust side runs through Postgres: both must produce each signature.
  it.each(fixtures.cases)("masks $fault as the server does", ({ input, signature }) => {
    expect(maskError(input)).toBe(signature);
  });

  it("gives one fault one signature, and two faults two", () => {
    const byFault = new Map<string, Set<string>>();
    for (const c of fixtures.cases) {
      const set = byFault.get(c.fault) ?? new Set<string>();
      set.add(maskError(c.input));
      byFault.set(c.fault, set);
    }
    for (const [fault, set] of byFault) expect([fault, set.size]).toEqual([fault, 1]);
    const signatures = [...byFault.values()].map((set) => [...set][0]);
    expect(new Set(signatures).size).toBe(byFault.size);
  });

  it("reads two expired credentials on two tenants as one cause", () => {
    const expired = fixtures.cases.filter((c) => c.fault === "expired-credential");
    expect(expired.length).toBeGreaterThanOrEqual(2);
    expect(new Set(expired.map((c) => maskError(c.input))).size).toBe(1);
  });

  it("reads a missing message as empty", () => {
    expect(maskError(null)).toBe("");
  });
});

describe("causesFrom", () => {
  // The dev deployment's real shape: one platform fault, one group per workspace.
  const seven = ["Demo", "Globex", "Vandelay", "Acme", "Initech", "Northwind", "Umbrella"].map(
    (name, i) =>
      group({
        workspace_id: `w-${i}`,
        workspace_name: name,
        occurrences: 830 + i,
        last_seen: `2026-12-02T0${i}:00:00Z`,
        latest_error: `${27 + i} of 30 rollups failed`
      })
  );

  it("states one fault once, with every workspace it reached beneath it", () => {
    const causes = causesFrom(seven);
    expect(causes).toHaveLength(1);
    expect(causes[0].occurrences).toBe(seven.reduce((n, g) => n + g.occurrences, 0));
    expect(causes[0].groups.map((g) => g.workspace_name)).toEqual([
      "Umbrella",
      "Northwind",
      "Initech",
      "Acme",
      "Vandelay",
      "Globex",
      "Demo"
    ]);
  });

  it("keeps the error from the group that fired last, and the widest window", () => {
    const [cause] = causesFrom(seven);
    expect(cause.error).toBe("33 of 30 rollups failed");
    expect(cause.lastSeen).toBe("2026-12-02T06:00:00Z");
    expect(cause.firstSeen).toBe("2026-11-25T00:00:00Z");
  });

  it("keeps two task types apart even when their messages match", () => {
    const causes = causesFrom([group(), group({ task_type: "compile" })]);
    expect(causes).toHaveLength(2);
    expect(new Set(causes.map((c) => c.id)).size).toBe(2);
  });

  it("sums dead jobs, and a dead job makes the cause danger even when quiet", () => {
    const [cause] = causesFrom([
      group({ dead: 1, last_seen: "2026-11-20T00:00:00Z" }),
      group({ workspace_id: "w-2", dead: 2, last_seen: "2026-11-21T00:00:00Z" })
    ]);
    expect(cause.dead).toBe(3);
    expect(causeTone(cause, NOW)).toBe("danger");
  });

  it("goes to warn once a cause with no dead job has been quiet a day", () => {
    const [quiet] = causesFrom([group({ last_seen: "2026-11-30T00:00:00Z" })]);
    const [live] = causesFrom([group()]);
    expect(causeTone(quiet, NOW)).toBe("warn");
    expect(causeTone(live, NOW)).toBe("danger");
  });

  it("puts the cause with the most failures first", () => {
    const causes = causesFrom([
      group({ signature: "a", occurrences: 1 }),
      group({ signature: "b", occurrences: 5 })
    ]);
    expect(causes.map((c) => c.signature)).toEqual(["b", "a"]);
  });
});

describe("causesInOrder", () => {
  it("keeps each task type together, the busiest type first", () => {
    const causes = causesFrom([
      group({ task_type: "compile", signature: "c1", occurrences: 3 }),
      group({ task_type: "custom", signature: "x1", occurrences: 2 }),
      group({ task_type: "compile", signature: "c2", occurrences: 1 }),
      group({ task_type: "custom", signature: "x2", occurrences: 9 })
    ]);
    expect(causesInOrder(causes).map((c) => c.signature)).toEqual(["x2", "x1", "c1", "c2"]);
  });
});

describe("jobsForCause", () => {
  it("matches the masked error and the task type, in every workspace", () => {
    const [cause] = causesFrom([group(), group({ workspace_id: "w-2" })]);
    const rows = [
      job({ task_id: "a" }),
      job({ task_id: "b", workspace_id: "w-2", run_error_message: "3 of 4 rollups failed" }),
      // The same workspace failing another way: the old ?q= filter showed it, this does not.
      job({ task_id: "c", run_error_message: "connection refused" }),
      job({ task_id: "d", task_type: "compile" })
    ];
    expect(jobsForCause(rows, cause).map((r) => r.task_id)).toEqual(["a", "b"]);
  });
});

describe("labels, summary and the URL", () => {
  it("names a cause by the first line of its current error", () => {
    const [cause] = causesFrom([group({ latest_error: "boom\nstack trace" })]);
    expect(causeLabel(cause)).toBe("boom");
    const [silent] = causesFrom([group({ latest_error: null, signature: "" })]);
    expect(causeLabel(silent)).toBe("No error recorded on the run");
  });

  it("says how many causes, failures and workspaces, or that nothing failed", () => {
    expect(causesSentence({ causes: 69, failures: 7112, workspaces: 9, dead: 0 }, 7)).toBe(
      "69 causes behind 7,112 failures in 9 workspaces, last 7 days."
    );
    expect(causesSentence({ causes: 1, failures: 1, workspaces: 1, dead: 0 }, 7)).toBe(
      "1 cause behind 1 failure in 1 workspace, last 7 days."
    );
    expect(causesSentence({ causes: 0, failures: 0, workspaces: 0, dead: 0 }, 7)).toBe(
      "Nothing has failed in the last 7 days."
    );
  });

  it("counts distinct workspaces, not groups, and not the no-workspace bucket", () => {
    const causes = causesFrom([
      group(),
      group({ signature: "other" }),
      group({ workspace_id: null, workspace_name: null, signature: "global" })
    ]);
    expect(causesSummary(causes)).toEqual({ causes: 3, failures: 30, workspaces: 1, dead: 0 });
  });

  it("is stable, so a pasted link still opens the same cause", () => {
    expect(causeId("custom", "# of # rollups failed")).toBe(
      causeId("custom", "# of # rollups failed")
    );
    expect(causeId("custom", "a")).not.toBe(causeId("compile", "a"));
  });

  it("carries the console's search, and never a job without its cause", () => {
    const current = new URLSearchParams("q=demo&cause=old&job=old");
    expect(causesHref("/admin/internal-jobs", current, { cause: "abc", job: "t-1" })).toBe(
      "/admin/internal-jobs?q=demo&cause=abc&job=t-1"
    );
    expect(causesHref("/admin/internal-jobs", current, { cause: null, job: "t-1" })).toBe(
      "/admin/internal-jobs?q=demo"
    );
  });

  it("links every path segment but the last", () => {
    const [cause] = causesFrom([group()]);
    const segments = causesPath(
      "/admin/internal-jobs",
      new URLSearchParams(),
      cause,
      job({ task_id: "custom:abcdefgh12345678" })
    );
    expect(segments.map((s) => s.label)).toEqual([
      "All causes",
      "27 of 30 rollups failed",
      "Demo · 12345678"
    ]);
    expect(segments.map((s) => Boolean(s.to))).toEqual([true, true, false]);
  });
});
