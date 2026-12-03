import { describe, expect, it } from "vitest";
import type { AdminOrgMeta, AdminUserRow, AdminWorkspaceRow } from "@/services/api/adminTenants";
import type { AirhouseFleet, AirhouseFleetRow } from "@/services/api/airhouseAdmin";
import type { WorkspaceCompileRow } from "@/services/api/compiles";
import type { QueueStatusCounts } from "@/services/api/internalJobs";
import type { OltpTenantRow } from "@/services/api/oltp";
import type { WorkspaceHealthEntry } from "@/services/api/workspaceHealth";
import type { AppHealth, AppHealthRow, FleetHealthResponse } from "@/types/apps";
import {
  airhouseReport,
  appsReport,
  compilesReport,
  evidenceAge,
  findStaleOrgs,
  healthReport,
  jobsReport,
  oltpReport,
  rankFindings,
  tenantsReport
} from "./findings";

/**
 * These decide whether the console says "you are needed". Three failure modes matter more
 * than the copy:
 *
 * - **crying wolf** — reporting a quiet queue or an unmeasured app as a problem, which
 *   teaches operators to skim past the page;
 * - **false calm** — a source that *failed to load* reading as healthy. This one shipped
 *   and was caught in review: every report fell through to its base "all clear" sentence
 *   on `undefined`, and the home rendered it under a green tick. The test meant to catch
 *   it asserted `ok` did not match `/All \d/` — which the base sentence satisfies while
 *   still claiming health. It passed for the wrong reason;
 * - **over-claiming** — speaking for a whole fleet from one page of it.
 */

const ws = (status: WorkspaceHealthEntry["status"], reasons: string[]): WorkspaceHealthEntry => ({
  workspace_id: `w-${Math.random()}`,
  workspace_name: "W",
  org_name: "O",
  status,
  reasons,
  dimensions: [],
  signals: null,
  reconciliation: [],
  smoke: [],
  smoke_probes: [],
  last_smoke_at: null,
  changed_at: null,
  // Checked a minute ago on an hourly schedule: a current verdict. Staleness has its
  // own cases below.
  checked_at: new Date(Date.now() - 60_000).toISOString(),
  schedule_enabled: true,
  interval_secs: 3600
});
const health = (...workspaces: WorkspaceHealthEntry[]) => ({ data: { workspaces } });

const counts = (over: Partial<QueueStatusCounts> = {}): QueueStatusCounts => ({
  queued: 0,
  claimed: 0,
  completed: 0,
  failed: 0,
  cancelled: 0,
  dead: 0,
  ...over
});
const stats = (last24h: Partial<QueueStatusCounts> = {}) => ({
  data: { last_1h: counts(), last_24h: counts(last24h), total: counts() }
});
const noWorkers = { data: undefined };
const fleetOf = (...workers: Array<{ worker_id: string; last_claim_at: string | null }>) => ({
  data: { supported: true, workers: workers.map((w) => ({ ...w, inflight_count: 0 })) }
});

const row = (over: Partial<WorkspaceCompileRow> = {}): WorkspaceCompileRow => ({
  workspace_id: "w",
  workspace_name: "W",
  org_name: null,
  workspace_path: null,
  current_revision_id: "r1",
  current_status: "ready",
  current_git_sha: null,
  latest_revision_id: "r1",
  latest_status: "ready",
  latest_started_at: null,
  last_ready_at: null,
  revision_count: 1,
  ready_count: 1,
  failed_count: 0,
  current_is_latest_ready: true,
  ...over
});
const compiles = (...rows: WorkspaceCompileRow[]) => ({ data: { rows } });

const app = (h: AppHealth, reason: string | null = null): AppHealthRow =>
  ({
    app_id: `a-${h}-${Math.random()}`,
    app_slug: "s",
    app_name: "A",
    org_id: "o",
    org_slug: "o",
    health: h,
    reason,
    requests: 0,
    failed: 0,
    baseline: null,
    window_minutes: 60
  }) as AppHealthRow;
const fleet = (apps: AppHealthRow[], configured = true) => ({
  data: {
    apps,
    total: apps.length,
    has_more: false,
    evaluated_at: "",
    observability_configured: configured
  } as FleetHealthResponse
});

describe("a source that failed to load", () => {
  /**
   * A control plane that is down must never render under the same green tick as a control
   * plane with nothing to report — on the page whose whole job is to answer *does
   * anything need me?*.
   */
  const cases = [
    ["workspace health", () => healthReport({ data: undefined, isError: true })],
    ["the job queue", () => jobsReport({ data: undefined, isError: true }, noWorkers)],
    ["compile revisions", () => compilesReport({ data: undefined, isError: true })],
    ["custom-app health", () => appsReport({ data: undefined, isError: true })]
  ] as const;

  for (const [what, run] of cases) {
    it(`says it could not check ${what}, rather than claiming health`, () => {
      const r = run();
      expect(r.okTone).toBe("unknown");
      expect(r.ok).toBe(`Couldn't check ${what}.`);
      expect(r.findings).toEqual([]);
    });
  }

  it("treats a resolved-but-empty response as unanswered too", () => {
    expect(healthReport({ data: undefined }).okTone).toBe("unknown");
  });

  it("calls the queue unknown when only the worker half failed", () => {
    expect(jobsReport(stats(), { data: undefined, isError: true }).okTone).toBe("unknown");
  });
});

describe("healthReport", () => {
  it("states the number of causes, not just the number of workspaces", () => {
    const same = "one shared failure";
    const r = healthReport(health(ws("unhealthy", [same]), ws("unhealthy", [same])));
    expect(r.findings[0].title).toContain("2 workspaces");
    expect(r.findings[0].detail).toBe("from 1 distinct cause");
  });

  it("is quiet when every workspace is healthy, and says how many it checked", () => {
    const r = healthReport(health(ws("healthy", []), ws("healthy", [])));
    expect(r.findings).toEqual([]);
    expect(r.ok).toBe("All 2 workspaces healthy · checked 1m ago.");
    expect(r.okTone).toBeUndefined();
  });

  it("reports degraded-only as a warning, not a failure", () => {
    expect(healthReport(health(ws("degraded", ["x"]))).findings[0].tone).toBe("warn");
  });
});

describe("jobsReport", () => {
  it("calls dead jobs a failure and merely failed ones a warning", () => {
    const r = jobsReport(stats({ dead: 2, failed: 5 }), noWorkers);
    expect(r.findings.map((f) => [f.id, f.tone])).toEqual([
      ["jobs-dead", "danger"],
      ["jobs-failed", "warn"]
    ]);
  });

  it("reads the 24h window, not all-time totals", () => {
    const r = jobsReport(
      { data: { last_1h: counts(), last_24h: counts(), total: counts({ dead: 99 }) } },
      noWorkers
    );
    expect(r.findings).toEqual([]);
  });

  it("flags a worker that has stopped claiming", () => {
    const r = jobsReport(
      stats(),
      fleetOf(
        { worker_id: "a", last_claim_at: new Date().toISOString() },
        { worker_id: "b", last_claim_at: new Date(Date.now() - 3_600_000).toISOString() }
      )
    );
    const stale = r.findings.find((f) => f.id === "jobs-stale-workers");
    expect(stale?.tone).toBe("danger");
    expect(stale?.detail).toBe("of 2 in the current fleet");
  });

  it("says so plainly when the entire fleet has gone stale", () => {
    const r = jobsReport(stats(), fleetOf({ worker_id: "a", last_claim_at: null }));
    expect(r.findings[0].detail).toBe("the whole fleet has stopped claiming");
  });

  it("does not cry wolf over an idle worker on a quiet queue", () => {
    const r = jobsReport(
      stats(),
      fleetOf({ worker_id: "a", last_claim_at: new Date(Date.now() - 120_000).toISOString() })
    );
    expect(r.findings).toEqual([]);
  });

  it("treats an unsupported deployment as a missing capability, not an outage", () => {
    const r = jobsReport(stats(), { data: { supported: false, workers: [] } });
    expect(r.findings).toEqual([]);
    expect(r.okTone).toBeUndefined();
  });
});

describe("compilesReport", () => {
  it("flags workspaces with no promoted revision as serving 503s", () => {
    const r = compilesReport(compiles(row({ current_status: "pending" }), row()));
    expect(r.findings[0].id).toBe("compiles-not-ready");
    expect(r.findings[0].tone).toBe("danger");
  });

  it("flags a workspace serving an older revision as a warning, not a failure", () => {
    const r = compilesReport(compiles(row({ current_is_latest_ready: false })));
    expect(r.findings.map((f) => [f.id, f.tone])).toEqual([["compiles-behind", "warn"]]);
  });

  it("is quiet when everything is ready and current", () => {
    const r = compilesReport(compiles(row(), row()));
    expect(r.findings).toEqual([]);
    expect(r.ok).toBe("All 2 workspaces compiled and up to date.");
  });

  it("does not speak for the whole fleet when the page came back full", () => {
    // A full page may be a truncated fleet: "All 2 workspaces compiled" would be a claim
    // about workspaces this request never saw.
    expect(compilesReport(compiles(row(), row()), 2).ok).toBe(
      "The 2 workspaces checked are compiled and up to date."
    );
  });

  it("still speaks plainly when the page came back short of the limit", () => {
    expect(compilesReport(compiles(row()), 2).ok).toBe("All 1 workspace compiled and up to date.");
  });
});

describe("appsReport", () => {
  it("flags a down app and quotes its reason", () => {
    const r = appsReport(fleet([app("down", "manifest invalid")]));
    expect(r.findings[0].tone).toBe("danger");
    expect(r.findings[0].detail).toBe("manifest invalid");
  });

  it("does not treat an app with no traffic as a problem", () => {
    expect(appsReport(fleet([app("quiet"), app("operational")])).findings).toEqual([]);
  });

  it("says capture is off rather than calling unmeasured apps healthy", () => {
    const r = appsReport(fleet([app("not_measured"), app("not_measured")], false));
    expect(r.findings).toEqual([]);
    expect(r.ok).toContain("observability capture is not configured");
    expect(r.okTone).toBe("muted");
  });

  it("leaves a genuinely clear source unqualified", () => {
    expect(appsReport(fleet([app("operational")])).okTone).toBeUndefined();
    expect(compilesReport(compiles(row())).okTone).toBeUndefined();
  });
});

describe("rankFindings", () => {
  it("puts every failure above every warning, across sources", () => {
    const ranked = rankFindings([
      compilesReport(compiles(row({ current_is_latest_ready: false }))),
      jobsReport(stats({ dead: 1 }), noWorkers)
    ]);
    expect(ranked.map((f) => f.tone)).toEqual(["danger", "warn"]);
  });

  it("carries the source through so a finding can be attributed", () => {
    const ranked = rankFindings([jobsReport(stats({ dead: 1 }), noWorkers)]);
    expect(ranked[0].source.label).toBe("Internal jobs");
  });

  it("returns nothing when every source is clear", () => {
    expect(
      rankFindings([compilesReport(compiles(row())), appsReport(fleet([app("operational")]))])
    ).toEqual([]);
  });

  it("does not turn an unanswered source into a finding", () => {
    // It belongs in the "could not be checked" line, not the attention list — a source
    // that is down is not a fleet problem to triage.
    expect(rankFindings([healthReport({ data: undefined, isError: true })])).toEqual([]);
  });
});

describe("tenantsReport", () => {
  const OLD = "2025-01-01T00:00:00Z";
  const org = (name: string, member_count: number, created_at = OLD) =>
    ({ id: name, name, slug: name, created_at, member_count }) as unknown as AdminOrgMeta;
  const user = (org_count: number, status = "active") =>
    ({ id: `u${Math.random()}`, org_count, status }) as unknown as AdminUserRow;
  const workspace = (name: string, status: string, org_id: string | null = "o") =>
    ({ id: name, name, status, org_id }) as unknown as AdminWorkspaceRow;

  it("is unanswered — not clear — when a directory it reads failed", () => {
    const r = tenantsReport({
      orgs: { data: [org("a", 2)] },
      users: { data: undefined, isError: true }
    });
    expect(r.findings).toEqual([]);
    expect(r.okTone).toBe("unknown");
  });

  it("reads only the directories it was given", () => {
    const r = tenantsReport({ orgs: { data: [org("a", 2)] } });
    expect(r.okTone).toBeUndefined();
    expect(r.ok).toMatch(/^1 org —/);
  });

  it("ranks a failed workspace as danger and the stranded tenants as warn", () => {
    const r = tenantsReport({
      orgs: { data: [org("empty", 0), org("busy", 3)] },
      users: { data: [user(0), user(0, "disabled"), user(2)] },
      workspaces: { data: [workspace("w1", "failed"), workspace("w2", "ready", null)] }
    });
    const byId = Object.fromEntries(r.findings.map((f) => [f.id, f]));
    expect(byId["tenants-failed-workspaces"].tone).toBe("danger");
    expect(byId["tenants-failed-workspaces"].to).toContain("status=failed");
    expect(byId["tenants-orphan-workspaces"].tone).toBe("warn");
    // Only the active org-less user counts.
    expect(byId["tenants-orgless-users"].title).toBe("1 active user in no org");
    expect(byId["tenants-stale-orgs"].detail).toBe("empty");
  });

  it("does not call a new empty org stale", () => {
    const now = Date.parse("2026-11-17T00:00:00Z");
    expect(findStaleOrgs([org("new", 0, "2026-11-10T00:00:00Z")], 90, now)).toEqual([]);
    expect(findStaleOrgs([org("old", 0, OLD)], 90, now)).toHaveLength(1);
  });
});

describe("compilesReport — a workspace failing behind a good revision", () => {
  it("is danger, not all clear, though its current revision is ready", () => {
    const r = compilesReport({
      data: {
        rows: [
          row({
            current_status: "ready",
            current_is_latest_ready: true,
            latest_status: "failed",
            failed_count: 52
          })
        ]
      }
    });
    expect(r.findings.map((f) => [f.id, f.tone])).toEqual([["compiles-failing", "danger"]]);
  });
});

/**
 * The trust fixes (2026-12-02): four places the home said "all clear" on prod when it
 * was not. Each case below is the prod shape that slipped past.
 */
describe("healthReport — a verdict nobody refreshed is not evidence", () => {
  const NOW = Date.parse("2026-12-02T14:00:00Z");
  const at = (iso: string, over: Partial<WorkspaceHealthEntry> = {}) => ({
    ...ws("healthy", []),
    checked_at: iso,
    ...over
  });

  it("does not call a fleet healthy on verdicts nobody refreshed", () => {
    // Scheduled, but the evaluator has not reached them since August: a platform problem.
    const r = healthReport(
      health(
        at("2026-12-02T13:51:00Z"),
        at("2026-08-31T10:24:36Z", { schedule_enabled: true }),
        at("2026-07-27T07:31:14Z", { schedule_enabled: null })
      ),
      NOW
    );
    expect(r.findings.map((f) => [f.id, f.tone])).toEqual([["health-stale", "warn"]]);
    expect(r.findings[0].title).toBe("2 workspaces not checked recently");
    expect(r.findings[0].detail).toBe("oldest Jul 27 — 1 scheduled, not evaluated, 1 no schedule");
  });

  it("reads all clear when the only stale rows opted out, and says how many", () => {
    // Prod, 2026-12-02: thirteen workspaces switched checks off in config.yml. Their
    // tenants chose that; nobody here can act on it, so it is not a finding.
    const r = healthReport(
      health(
        at("2026-12-02T13:51:00Z"),
        at("2026-08-31T10:24:36Z", { schedule_enabled: false }),
        at("2026-08-03T16:04:53Z", { schedule_enabled: false, status: "unhealthy", reasons: ["x"] })
      ),
      NOW
    );
    expect(r.findings).toEqual([]);
    expect(r.ok).toBe("All 1 workspace healthy · checked 9m ago · 2 opted out.");
  });

  it("does not count a stale workspace's old failure as a current one", () => {
    const r = healthReport(
      health(at("2026-08-03T16:04:53Z", { status: "unhealthy", reasons: ["old"] })),
      NOW
    );
    expect(r.findings.map((f) => f.id)).toEqual(["health-stale"]);
  });

  it("measures stale against the workspace's own interval", () => {
    // Two and a half hours old: current on a daily schedule, stale on an hourly one.
    const old = "2026-12-02T11:30:00Z";
    expect(healthReport(health(at(old, { interval_secs: 86_400 })), NOW).findings).toEqual([]);
    expect(healthReport(health(at(old, { interval_secs: 600 })), NOW).findings).toHaveLength(1);
  });

  it("names the age of the oldest check behind an all-clear", () => {
    const r = healthReport(health(at("2026-12-02T13:50:00Z"), at("2026-12-02T12:00:00Z")), NOW);
    expect(r.ok).toBe("All 2 workspaces healthy · checked 2h ago.");
  });
});

describe("evidenceAge", () => {
  const NOW = Date.parse("2026-12-02T14:00:00Z");
  it("is coarse: minutes, hours, then days", () => {
    expect(evidenceAge("2026-12-02T13:59:50Z", NOW)).toBe("checked just now");
    expect(evidenceAge("2026-12-02T13:15:00Z", NOW)).toBe("checked 45m ago");
    expect(evidenceAge("2026-12-02T11:00:00Z", NOW)).toBe("checked 3h ago");
    expect(evidenceAge("2026-11-28T14:00:00Z", NOW)).toBe("checked 4d ago");
    expect(evidenceAge(null, NOW)).toBeNull();
  });
});

describe("compilesReport — a compile refused before it wrote a revision", () => {
  it("reads failing, not up to date", () => {
    // Gia Foods on prod: last revision ready in September, a DuckDB-file refusal every ~6h.
    const r = compilesReport(
      compiles(
        row({ latest_status: "ready", latest_attempt_failed_at: "2026-12-02T08:59:25Z" }),
        row()
      )
    );
    expect(r.findings.map((f) => [f.id, f.tone])).toEqual([["compiles-failing", "danger"]]);
    expect(r.findings[0].title).toBe("1 workspace failing to compile");
  });
});

describe("jobsReport — retired workers", () => {
  const now = Date.now();
  const ago = (mins: number) => new Date(now - mins * 60_000).toISOString();
  const pod = (rs: string, suffix: string) => `local·oxy-worker-${rs}-${suffix}·abcd1234`;

  it("does not alarm over earlier rollouts' pods", () => {
    // Prod: 3 pods of the current ReplicaSet claiming, 9 of three older ones silent.
    const current = ["nxhhg", "5jzxj", "72wln"].map((p) => ({
      worker_id: pod("6c87bd6bd7", p),
      last_claim_at: ago(1)
    }));
    const old = [
      ["69759f9bdb", "mhsjb", 180],
      ["69759f9bdb", "qzwmk", 180],
      ["9d8c5fd7b", "ldwc5", 440],
      ["796b9bc88c", "87jdp", 680]
    ].map(([rs, p, m]) => ({
      worker_id: pod(rs as string, p as string),
      last_claim_at: ago(m as number)
    }));
    const r = jobsReport(stats(), fleetOf(...current, ...old), now);
    expect(r.findings).toEqual([]);
    expect(r.ok).toBe("Queue clear; 3 workers answering (4 retired) · last claim 1m ago.");
  });

  it("still flags a current-rollout pod that stopped claiming", () => {
    const r = jobsReport(
      stats(),
      fleetOf(
        { worker_id: pod("6c87bd6bd7", "nxhhg"), last_claim_at: ago(1) },
        { worker_id: pod("6c87bd6bd7", "5jzxj"), last_claim_at: ago(30) }
      ),
      now
    );
    expect(r.findings.map((f) => [f.id, f.detail])).toEqual([
      ["jobs-stale-workers", "of 2 in the current fleet"]
    ]);
  });
});

describe("oltpReport", () => {
  const tenant = (org_name: string, over: Partial<OltpTenantRow> = {}): OltpTenantRow => ({
    org_id: org_name,
    org_name,
    database: "db",
    host: "h",
    provider: "neon",
    region: "r",
    status: "active",
    schemas: [],
    analyst_ready: true,
    platform_drift: false,
    ...over
  });

  it("reports drift as its own warning, as the OLTP page counts it", () => {
    const r = oltpReport({
      data: [
        tenant("A", { platform_drift: true }),
        tenant("B", { platform_drift: true }),
        tenant("C", { analyst_ready: false }),
        tenant("D"),
        tenant("E", { status: "none" }),
        tenant("F", { status: "pending_delete", platform_drift: true })
      ]
    });
    expect(r.findings.map((f) => [f.id, f.tone, f.title])).toEqual([
      ["oltp-broken", "danger", "1 org database not serving"],
      ["oltp-drift", "warn", "2 org databases with schema drift"]
    ]);
    expect(r.findings[1].detail).toBe("platform schema behind — A, B");
  });

  it("is clear, and counts only provisioned databases, when nothing is wrong", () => {
    const r = oltpReport({ data: [tenant("A"), tenant("B", { status: "none" })] });
    expect(r.findings).toEqual([]);
    expect(r.ok).toBe("All 1 org database serving.");
  });

  it("is unanswered when the fleet did not load", () => {
    expect(oltpReport({ data: undefined, isError: true }).okTone).toBe("unknown");
  });
});

describe("airhouseReport", () => {
  const NOW = Date.parse("2026-12-02T14:00:00Z");
  const DAY = 86_400_000;
  const wh = (org_name: string, over: Partial<AirhouseFleetRow> = {}): AirhouseFleetRow =>
    ({
      workspace_id: org_name,
      workspace_name: "w",
      org_id: org_name,
      org_name,
      status: "active",
      service_account_ready: true,
      sa_rotated_at: null,
      sa_created_at: new Date(NOW - 10 * DAY).toISOString(),
      ...over
    }) as AirhouseFleetRow;
  const fleetData = (
    rows: AirhouseFleetRow[],
    provisionedCut = false
  ): { data: AirhouseFleet } => ({
    data: { rows, truncated: { unprovisioned: false, provisioned: provisionedCut } }
  });

  it("flags keys never rotated in 90 days, and leaves a new one alone", () => {
    // Prod: amber "never rotated · 199d" on the Airhouse page, nothing on the home.
    const r = airhouseReport(
      fleetData([wh("Old", { sa_created_at: new Date(NOW - 199 * DAY).toISOString() }), wh("New")]),
      NOW
    );
    expect(r.findings.map((f) => [f.id, f.tone, f.title])).toEqual([
      ["airhouse-keys", "warn", "1 Airhouse key never rotated"]
    ]);
    expect(r.findings[0].detail).toBe("90+ days old — Old");
  });

  it("calls a warehouse with no service account a failure", () => {
    const r = airhouseReport(fleetData([wh("X", { service_account_ready: false })]), NOW);
    expect(r.findings[0]).toMatchObject({ id: "airhouse-attention", tone: "danger" });
  });

  it("does not speak for warehouses it did not read", () => {
    const r = airhouseReport(fleetData([wh("A")], true), NOW);
    expect(r.ok).toBe("The 1 warehouse read: all serving, keys in date.");
  });
});

describe("tenantsReport — counts from one page", () => {
  const user = (org_count: number) =>
    ({ id: `u${Math.random()}`, org_count, status: "active" }) as unknown as AdminUserRow;

  it("counts the users the linked list shows, so not service accounts", () => {
    const sa = { ...user(0), is_service_account: true } as AdminUserRow;
    const r = tenantsReport({ users: { data: [user(0), sa] }, pageSize: 200 });
    expect(r.findings[0].title).toBe("1 active user in no org");
  });

  it("uses the server's exact org-less total, so a full page no longer reads as a floor", () => {
    const users = Array.from({ length: 3 }, (_, i) => user(i === 0 ? 0 : 1));
    const page = (total: number | null) => ({ data: { rows: [], total, hasMore: false } });
    // #4892's `filter=no-org` list counted 120: the page of 3 saw one.
    const exact = tenantsReport({ users: { data: users }, orglessTotal: page(120), pageSize: 3 });
    expect(exact.findings[0].title).toBe("120 active users in no org");
    // No total (an older server) or a failed count: back to the page, and a floor.
    const noTotal = tenantsReport({
      users: { data: users },
      orglessTotal: page(null),
      pageSize: 3
    });
    expect(noTotal.findings[0].title).toBe("1+ active users in no org");
    const failed = tenantsReport({
      users: { data: users },
      orglessTotal: { data: undefined, isError: true },
      pageSize: 3
    });
    expect(failed.findings[0].title).toBe("1+ active users in no org");
    // A total of zero is an answer: nobody is stranded, whatever the page shows.
    expect(
      tenantsReport({ users: { data: users }, orglessTotal: page(0), pageSize: 3 }).findings
    ).toEqual([]);
  });

  it("links the org-less finding to exactly those users", () => {
    const r = tenantsReport({ users: { data: [user(0)] }, pageSize: 200 });
    expect(r.findings[0].to).toBe("/admin/tenants?type=users&filter=no-org");
  });

  it("says 200+ when the page came back full", () => {
    const users = Array.from({ length: 3 }, (_, i) => user(i === 0 ? 0 : 1));
    const full = tenantsReport({ users: { data: users }, pageSize: 3 });
    expect(full.findings[0].title).toBe("1+ active users in no org");
    const short = tenantsReport({ users: { data: users.slice(1) }, pageSize: 3 });
    expect(short.ok).toBe("2 users — nothing stranded.");
  });
});
