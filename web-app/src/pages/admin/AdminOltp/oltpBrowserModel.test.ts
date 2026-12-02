import { describe, expect, it } from "vitest";
import type { OltpTenantRow } from "@/services/api/oltp";
import {
  fleetSummary,
  needsAttention,
  oltpHref,
  oltpPath,
  orgsInOrder,
  PROVISIONED_GROUP,
  tenantProblem,
  UNPROVISIONED_GROUP
} from "./oltpBrowserModel";

const tenant = (over: Partial<OltpTenantRow> = {}): OltpTenantRow => ({
  org_id: "o1",
  org_name: "Acme",
  database: "oxy_org_acme",
  host: "db.local",
  provider: "neon",
  region: "us-west-2",
  status: "active",
  schemas: [{ schema: "app_bookings", kind: "app", analytics_visible: false }],
  analyst_ready: true,
  platform_drift: false,
  ...over
});

describe("tenantProblem", () => {
  it("is null for a serving tenant and for an org with no database", () => {
    expect(tenantProblem(tenant())).toBeNull();
    expect(tenantProblem(tenant({ status: "none", analyst_ready: false }))).toBeNull();
  });

  it("names the worst problem only, in the order it breaks things", () => {
    const all = { analyst_ready: false, platform_drift: true };
    expect(tenantProblem(tenant({ status: "failed", ...all }))).toEqual({
      label: "failed",
      tone: "danger"
    });
    expect(tenantProblem(tenant(all))).toMatchObject({ label: "no analyst", tone: "danger" });
    expect(tenantProblem(tenant({ platform_drift: true }))).toMatchObject({
      label: "drift",
      tone: "warn"
    });
  });

  it("says what a one-word problem means, for a screen reader", () => {
    expect(tenantProblem(tenant({ platform_drift: true }))?.detail).toBe(
      "platform schema behind the expected version"
    );
    expect(tenantProblem(tenant({ analyst_ready: false }))?.detail).toBe(
      "read-only analyst role not minted"
    );
  });

  it("names an unknown status rather than calling it healthy", () => {
    expect(tenantProblem(tenant({ status: "provisioning" }))).toEqual({
      label: "provisioning",
      tone: "warn"
    });
  });
});

describe("needsAttention", () => {
  it("does not count a tenant on its way out", () => {
    const leaving = tenant({ status: "pending_delete", platform_drift: true });
    expect(tenantProblem(leaving)?.label).toBe("deleting");
    expect(needsAttention(leaving)).toBe(false);
  });

  it("counts every live problem", () => {
    expect(needsAttention(tenant({ analyst_ready: false }))).toBe(true);
    expect(needsAttention(tenant({ status: "failed" }))).toBe(true);
    expect(needsAttention(tenant())).toBe(false);
  });
});

describe("orgsInOrder", () => {
  const rows = [
    tenant({ org_id: "z", org_name: "zeta", status: "none", schemas: [] }),
    tenant({ org_id: "b", org_name: "Beta" }),
    tenant({ org_id: "a", org_name: "alpha", status: "none", schemas: [] }),
    tenant({ org_id: "c", org_name: "Charlie", platform_drift: true })
  ];

  it("puts provisioned orgs first, each group alphabetical regardless of case", () => {
    expect(orgsInOrder(rows, "").map(({ row, group }) => [row.org_id, group])).toEqual([
      ["b", PROVISIONED_GROUP],
      ["c", PROVISIONED_GROUP],
      ["a", UNPROVISIONED_GROUP],
      ["z", UNPROVISIONED_GROUP]
    ]);
  });

  it("filters both groups, matching a schema name too", () => {
    expect(orgsInOrder(rows, "ALPHA").map(({ row }) => row.org_id)).toEqual(["a"]);
    expect(orgsInOrder(rows, "bookings").map(({ row }) => row.org_id)).toEqual(["b", "c"]);
  });
});

describe("fleetSummary", () => {
  it("counts schemas and attention over provisioned tenants only", () => {
    expect(
      fleetSummary([
        tenant(),
        tenant({ org_id: "2", analyst_ready: false }),
        tenant({ org_id: "3", status: "pending_delete" }),
        tenant({ org_id: "4", status: "none", schemas: [] })
      ])
    ).toEqual({ provisioned: 3, total: 4, schemaCount: 3, attention: 1, unprovisioned: 1 });
  });
});

describe("oltpHref and oltpPath", () => {
  it("drops a schema with no org and keeps the filter", () => {
    expect(oltpHref(null, "app_x", "")).toBe("/admin/oltp");
    expect(oltpHref("o1", "app_x", "ac")).toBe("/admin/oltp?q=ac&org=o1&schema=app_x");
  });

  it("links every segment but the last", () => {
    expect(oltpPath(null, null, "")).toEqual([{ label: "All databases" }]);
    expect(oltpPath(tenant(), "app_bookings", "")).toEqual([
      { label: "All databases", to: "/admin/oltp" },
      { label: "Acme", to: "/admin/oltp?org=o1" },
      { label: "app_bookings" }
    ]);
  });
});
