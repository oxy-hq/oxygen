import { describe, expect, it } from "vitest";
import { FLEET_TENANTS, failed, tenant, tenantDetail } from "./monitorFixtures";
import { tenantKpis, tenantReasonLines } from "./tenantModel";

const kpi = (detail: ReturnType<typeof tenantDetail>, id: string) => {
  const found = tenantKpis(detail).find((k) => k.id === id);
  if (!found) throw new Error(`no kpi ${id}`);
  return found;
};

describe("tenantKpis", () => {
  it("leads with storage, files waiting, traffic and writes", () => {
    const detail = tenantDetail();
    expect(tenantKpis(detail).map((k) => k.id)).toEqual([
      "stored",
      "waiting",
      "queries",
      "p95",
      "writes",
      "lock"
    ]);
    expect(kpi(detail, "stored").value).toBe("410.0 GiB");
    expect(kpi(detail, "stored").caption).toBe("6,000,000 rows in 18 tables");
    expect(kpi(detail, "waiting").value).toBe("1,204");
    expect(kpi(detail, "waiting").tone).toBe("danger");
    expect(kpi(detail, "p95").value).toBe("1.8 s");
  });

  it("is a dash for what was not measured, never zero", () => {
    const detail = tenantDetail({
      tenant: tenant({ storage: null, compaction: null, traffic: null, writes_24h: null }),
      sources: { ...tenantDetail().sources, fleet: failed(), pods: failed() }
    });
    for (const id of ["stored", "waiting", "queries", "p95", "writes", "lock"]) {
      expect(kpi(detail, id).value).toBeNull();
    }
    expect(kpi(detail, "queries").caption).toBe("pods not read");
  });

  it("says who holds the write lock: free, held, and held long with writers behind it", () => {
    const base = tenant().traffic;
    if (!base) throw new Error("the fixture tenant has traffic");
    const lock = (traffic: Partial<typeof base>) =>
      kpi(tenantDetail({ tenant: tenant({ traffic: { ...base, ...traffic } }) }), "lock");
    const free = lock({ write_lock_held_ms: null, writes_waiting: 0 });
    expect([free.value, free.tone, free.quiet]).toEqual(["free", undefined, true]);
    const brief = lock({ write_lock_held_ms: 4_000, writes_waiting: 0 });
    expect(brief.tone).toBeUndefined();
    const stuck = lock({ write_lock_held_ms: 610_000, writes_waiting: 3 });
    expect([stuck.value, stuck.tone, stuck.caption]).toEqual([
      "held 10m",
      "danger",
      "3 writers waiting"
    ]);
    expect(lock({ write_lock_held_ms: 610_000, writes_waiting: 0 }).tone).toBe("warn");
  });

  it("fades a measured zero", () => {
    const base = FLEET_TENANTS[2].compaction;
    if (!base) throw new Error("fixture has compaction");
    const detail = tenantDetail({
      tenant: tenant({ compaction: { ...base, backlog_files: 0 } })
    });
    expect(kpi(detail, "waiting").value).toBe("0");
    expect(kpi(detail, "waiting").quiet).toBe(true);
  });
});

describe("tenantReasonLines", () => {
  it("lists what could not be read before Airhouse's own reasons", () => {
    expect(
      tenantReasonLines({
        tenant: tenant({ usage_error: "scan failed", reasons: ["many small files (3 tables)"] }),
        sources: tenantDetail().sources
      })
    ).toEqual(["Storage not read: scan failed", "many small files (3 tables)"]);
    expect(tenantReasonLines({ tenant: tenant(), sources: tenantDetail().sources })).toEqual([]);
  });

  it("says Airhouse does not list a tenant only when Airhouse said so", () => {
    const sources = tenantDetail().sources;
    expect(tenantReasonLines({ tenant: tenant({ known_to_airhouse: false }), sources })).toEqual([
      "Oxy has this tenant and Airhouse does not list it."
    ]);
    const unread = tenantReasonLines({
      tenant: tenant({ known_to_airhouse: null }),
      sources: { ...sources, fleet: failed("pool timed out") }
    });
    expect(unread).toEqual(["This tenant could not be read from Airhouse. pool timed out"]);
  });
});
