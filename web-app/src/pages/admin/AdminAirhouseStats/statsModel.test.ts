import { describe, expect, it } from "vitest";
import { counters, stats, tenant } from "./fixtures";
import {
  atInstanceLimit,
  formatBytes,
  formatDuration,
  podProblems,
  readAt,
  sourceNotices,
  statsKpis,
  tenantName,
  tenantProblems
} from "./statsModel";

const kpi = (s: ReturnType<typeof stats>, id: string) => {
  const found = statsKpis(s).find((k) => k.id === id);
  if (!found) throw new Error(`no kpi ${id}`);
  return found;
};

describe("formatDuration", () => {
  it("reads at the size of the thing", () => {
    expect(formatDuration(45)).toBe("45 ms");
    expect(formatDuration(8300)).toBe("8.3 s");
    expect(formatDuration(496_000)).toBe("8 min 16 s");
    expect(formatDuration(3 * 3_600_000 + 5 * 60_000)).toBe("3 h 5 min");
    expect(formatDuration(2 * 86_400_000 + 4 * 3_600_000)).toBe("2 d 4 h");
  });
});

describe("readAt", () => {
  it("is a UTC clock time", () => {
    expect(readAt("2026-12-04T07:01:39.123456Z")).toBe("07:01:39 UTC");
    expect(readAt("not a time")).toBe("not a time");
  });
});

describe("formatBytes", () => {
  it("uses binary units", () => {
    expect(formatBytes(900)).toBe("900 B");
    expect(formatBytes(1536)).toBe("1.5 KiB");
    expect(formatBytes(5 * 1024 ** 3)).toBe("5.0 GiB");
  });
});

describe("tenantName", () => {
  it("names the workspace, and falls back to the Airhouse id", () => {
    expect(tenantName(tenant())).toBe("Acme / default");
    expect(tenantName(tenant({ org_name: null }))).toBe("default");
    expect(tenantName(tenant({ workspace_name: null, org_name: null }))).toBe("oxy-ws-acme");
  });
});

describe("tenantProblems", () => {
  it("says nothing about a healthy tenant", () => {
    expect(tenantProblems(tenant())).toEqual([]);
  });

  it("flags compaction that stopped, ahead of the tier", () => {
    const t = tenant();
    const labels = tenantProblems({
      ...t,
      health: t.health && { ...t.health, tier: "critical" },
      compaction: t.compaction && { ...t.compaction, stalled: true }
    }).map((p) => p.label);
    expect(labels).toEqual(["compaction stalled", "critical"]);
  });

  it("flags a tenant Airhouse could not read, and one it does not list", () => {
    expect(
      tenantProblems(tenant({ health: null, health_error: "scan timed out" })).map((p) => p.label)
    ).toEqual(["unread"]);
    expect(
      tenantProblems(tenant({ known_to_airhouse: false, health: null, usage: null }))[0]
    ).toEqual({ label: "not in Airhouse", tone: "danger" });
  });

  it("flags rejected queries as a warning", () => {
    expect(tenantProblems(tenant({ queries: { total: 957, rejected: 4 } }))).toEqual([
      { label: "4 rejected", tone: "warn" }
    ]);
  });
});

describe("podProblems", () => {
  it("says nothing about a quiet pod", () => {
    expect(podProblems(counters())).toEqual([]);
  });

  // 2026-10-29: the analytics pod at its connection cap, 25 refused, under 1% CPU.
  it("flags refused connections and an open circuit breaker as danger", () => {
    const problems = podProblems(
      counters({ connections_rejected: 25, circuit_breaker_state: "Open" })
    );
    expect(problems).toEqual([
      { label: "circuit breaker Open", tone: "danger" },
      { label: "25 connections refused", tone: "danger" }
    ]);
  });

  // 2026-12-03: writes waiting minutes behind another writer's transaction.
  it("flags writes that waited over a minute, and a tenant over its limit", () => {
    const labels = podProblems(
      counters({ long_write_lock_waits: 131, tenant_connection_refusals: 7, connections_queued: 2 })
    ).map((p) => p.label);
    expect(labels).toEqual(["7 over a tenant's limit", "2 queued", "131 writes waited over 60 s"]);
  });

  it("does not invent a problem from a counter the pod does not export", () => {
    expect(
      podProblems(
        counters({
          long_write_lock_waits: null,
          tenant_connection_refusals: null,
          connections_queued: null,
          instances_resident: null
        })
      )
    ).toEqual([]);
  });
});

describe("atInstanceLimit", () => {
  it("needs every slot taken and an eviction", () => {
    const full = { instances_resident: 3, max_instances: 3 };
    expect(atInstanceLimit(counters({ ...full, instance_evictions: 9 }))).toBe(true);
    expect(atInstanceLimit(counters({ ...full, instance_evictions: 0 }))).toBe(false);
    expect(atInstanceLimit(counters({ instances_resident: 2, instance_evictions: 9 }))).toBe(false);
    expect(atInstanceLimit(counters({ max_instances: null, instance_evictions: 9 }))).toBe(false);
  });
});

describe("sourceNotices", () => {
  it("lists what failed, and not what is only not configured", () => {
    const s = stats();
    expect(sourceNotices(s.sources)).toEqual([]);
    const notices = sourceNotices({
      ...s.sources,
      health: { state: "unavailable", reason: "Airhouse answered 503: pool timed out" },
      data_planes: { state: "not_configured", reason: "AIRHOUSE_DP_STATS_HOSTS is not set" }
    });
    expect(notices).toEqual([
      { id: "health", label: "File health", reason: "Airhouse answered 503: pool timed out" }
    ]);
  });
});

describe("statsKpis", () => {
  it("has no colour when nothing is wrong", () => {
    expect(statsKpis(stats()).filter((k) => k.tone)).toEqual([]);
    expect(kpi(stats(), "compaction").quiet).toBe(true);
  });

  it("draws a number that was not read as not measured, never as zero", () => {
    const s = stats();
    const blind = stats({
      fleet: { ...s.fleet, tier: null, bytes: null, writes_24h: null, long_write_lock_waits: null },
      sources: {
        ...s.sources,
        data_planes: { state: "not_configured", reason: "AIRHOUSE_DP_STATS_HOSTS is not set" }
      }
    });
    for (const id of ["health", "stored", "writes", "lock-waits"]) {
      expect(kpi(blind, id).value, id).toBeNull();
    }
  });

  // The maintenance history did not answer, so nobody checked for a stall.
  it("does not report 0 stalled when the maintenance history was not read", () => {
    const s = stats();
    const blind = kpi(stats({ fleet: { ...s.fleet, stalled: null } }), "compaction");
    expect(blind.value).toBeNull();
    expect(blind.quiet).toBe(false);
    expect(blind.tone).toBeUndefined();
  });

  it("colours stalled compaction, an unread tenant and long lock waits", () => {
    const s = stats();
    const bad = stats({
      fleet: {
        ...s.fleet,
        tier: "critical",
        stalled: 1,
        unread: 2,
        backlog_files: 14_000,
        long_write_lock_waits: 131
      }
    });
    expect(kpi(bad, "compaction")).toMatchObject({
      value: "1 stalled",
      tone: "danger",
      caption: "14,000 files waiting"
    });
    expect(kpi(bad, "health")).toMatchObject({ value: "critical", tone: "danger" });
    expect(kpi(bad, "tenants")).toMatchObject({ tone: "danger", caption: "2 not read" });
    expect(kpi(bad, "lock-waits")).toMatchObject({ value: "131", tone: "warn" });
  });
});
