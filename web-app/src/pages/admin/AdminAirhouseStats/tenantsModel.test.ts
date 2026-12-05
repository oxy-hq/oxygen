import { describe, expect, it } from "vitest";
import { FLEET_TENANTS, INITECH, tenant } from "./monitorFixtures";
import {
  cutNote,
  filterTenants,
  gridTemplate,
  lastMerge,
  parseSort,
  sortTenants,
  tenantColumns,
  tenantCount,
  tenantLabel,
  tenantProblems
} from "./tenantsModel";

const ids = (tenants: { tenant_id: string }[]) => tenants.map((t) => t.tenant_id);

describe("tenantColumns", () => {
  it("leaves out the three traffic columns when the pods were not read", () => {
    const withPods = tenantColumns(true).map((c) => c.id);
    const without = tenantColumns(false).map((c) => c.id);
    expect(withPods).toEqual(
      expect.arrayContaining(["queries", "failed", "p95", "stored", "waiting", "writes"])
    );
    expect(without).not.toEqual(expect.arrayContaining(["queries"]));
    expect(without).toEqual(["tenant", "attention", "stored", "waiting", "merge", "writes"]);
  });

  it("gives every column one grid track", () => {
    const columns = tenantColumns(true);
    expect(gridTemplate(columns).split(/\s(?![^(]*\))/)).toHaveLength(columns.length);
  });
});

describe("filterTenants", () => {
  it("matches workspace, org and id, in any case", () => {
    expect(ids(filterTenants(FLEET_TENANTS, "poke"))).toEqual(["oxy-ws-pokehouse"]);
    expect(ids(filterTenants(FLEET_TENANTS, "ANALYTICS"))).toEqual(["oxy-ws-globex"]);
    expect(ids(filterTenants(FLEET_TENANTS, "ws-initech"))).toEqual(["oxy-ws-initech"]);
    expect(filterTenants(FLEET_TENANTS, "  ")).toBe(FLEET_TENANTS);
    expect(filterTenants(FLEET_TENANTS, "nobody")).toEqual([]);
  });
});

describe("sortTenants", () => {
  it("keeps the server's order without a sort", () => {
    expect(sortTenants(FLEET_TENANTS, null)).toBe(FLEET_TENANTS);
  });

  it("puts the largest first and tenants with no value last", () => {
    expect(ids(sortTenants(FLEET_TENANTS, "stored"))).toEqual([
      "oxy-ws-pokehouse",
      "oxy-ws-globex",
      "oxy-ws-acme",
      "oxy-ws-initech",
      "oxy-ws-umbrella",
      "oxy-ws-hooli"
    ]);
    // Initech and Hooli have no traffic: they follow every tenant that has some.
    expect(ids(sortTenants(FLEET_TENANTS, "queries")).slice(-2)).toEqual([
      "oxy-ws-initech",
      "oxy-ws-hooli"
    ]);
  });

  it("does not change the list it was given", () => {
    const before = ids(FLEET_TENANTS);
    sortTenants(FLEET_TENANTS, "p95");
    expect(ids(FLEET_TENANTS)).toEqual(before);
  });
});

describe("parseSort", () => {
  it("accepts the four columns and nothing else", () => {
    expect(parseSort("p95")).toBe("p95");
    expect(parseSort("rows")).toBeNull();
    expect(parseSort(null)).toBeNull();
  });
});

describe("tenantProblems", () => {
  it("says nothing about a healthy tenant", () => {
    expect(tenantProblems(tenant())).toEqual([]);
  });

  it("names a tenant that was not read, one that stalled and one holding a lock", () => {
    const [pokehouse] = FLEET_TENANTS;
    expect(tenantProblems(pokehouse).map((p) => p.label)).toEqual([
      "compaction stalled",
      "lock held 4m",
      "critical"
    ]);
    expect(tenantProblems(pokehouse)[1].tone).toBe("danger");
    expect(tenantProblems(tenant({ usage_error: "scan failed" }))[0]).toEqual({
      label: "not read",
      tone: "danger"
    });
    expect(tenantProblems(FLEET_TENANTS[5])[0].label).toBe("not in Airhouse");
  });

  it("does not tag a lock held briefly, and warns when nobody waits", () => {
    const base = tenant().traffic;
    if (!base) throw new Error("fixture has traffic");
    expect(tenantProblems(tenant({ traffic: { ...base, write_lock_held_ms: 3_000 } }))).toEqual([]);
    const held = tenantProblems(
      tenant({ traffic: { ...base, write_lock_held_ms: 90_000, writes_waiting: 0 } })
    );
    expect(held).toEqual([{ label: "lock held 1m", tone: "warn" }]);
  });
});

describe("labels", () => {
  it("shows the id in place of a workspace name that is missing", () => {
    expect(tenantLabel(tenant())).toEqual({ primary: "default", secondary: "Acme", mono: false });
    expect(tenantLabel(tenant({ ...INITECH }))).toEqual({
      primary: "oxy-ws-initech",
      secondary: null,
      mono: true
    });
  });

  it("reads the last merge, and how long it has been", () => {
    expect(lastMerge(null)).toBe("—");
    const stalled = FLEET_TENANTS[0].maintenance;
    expect(lastMerge(stalled)).toBe("none in 16 runs");
  });

  it("says how many rows came when the server cut the list", () => {
    expect(cutNote(500, 1_234)).toBe(
      "The first 500 of 1,234 tenants, worst first. The filter and the sort reach only these."
    );
  });

  it("counts under a filter", () => {
    expect(tenantCount(6, 6)).toBe("6 tenants");
    expect(tenantCount(1, 6)).toBe("1 of 6 tenants");
    expect(tenantCount(1, 1)).toBe("1 tenant");
  });
});
