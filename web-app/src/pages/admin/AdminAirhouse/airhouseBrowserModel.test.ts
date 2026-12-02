import { describe, expect, it } from "vitest";
import type { AirhouseFleetRow } from "@/services/api/airhouseAdmin";
import {
  airhouseHref,
  airhousePath,
  fleetSummary,
  groupByOrg,
  matchesQuery,
  NO_ORG,
  orgProblem,
  orgsInOrder,
  PROVISIONED_GROUP,
  UNPROVISIONED_GROUP,
  workspaceProblem,
  workspacesInOrder
} from "./airhouseBrowserModel";

const row = (over: Partial<AirhouseFleetRow>): AirhouseFleetRow => ({
  workspace_id: "w",
  workspace_name: "ws",
  org_id: "org-a",
  org_name: "Acme",
  status: "active",
  tenant_id: "t",
  bucket: "bucket",
  prefix: "",
  service_account_ready: true,
  sa_rotated_at: null,
  created_at: null,
  service_account_id: null,
  sa_created_at: null,
  bearer_max_role: null,
  bearer_max_ttl_secs: null,
  ...over
});

const healthy = row({ workspace_id: "w-ok", workspace_name: "analytics" });
const broken = row({
  workspace_id: "w-broken",
  workspace_name: "billing",
  service_account_ready: false
});
const suspended = row({ workspace_id: "w-susp", workspace_name: "ops", status: "suspended" });
const none = row({
  workspace_id: "w-none",
  workspace_name: "scratch",
  status: "none",
  tenant_id: "",
  bucket: "",
  service_account_ready: false
});

describe("workspaceProblem", () => {
  it("is silent for a warehouse that can serve, and for a workspace with none", () => {
    expect(workspaceProblem(healthy)).toBeNull();
    // No warehouse is a group heading, not a problem: its service account being "not
    // ready" is not a finding when there is no tenant to own one.
    expect(workspaceProblem(none)).toBeNull();
  });

  it("calls a missing service account loudly, and a status by its name", () => {
    expect(workspaceProblem(broken)).toEqual({ label: "no account", tone: "danger" });
    expect(workspaceProblem(suspended)).toEqual({ label: "suspended", tone: "warn" });
  });
});

describe("orgProblem", () => {
  const org = (workspaces: AirhouseFleetRow[]) => groupByOrg(workspaces)[0];

  it("is null when every warehouse serves", () => {
    expect(orgProblem(org([healthy, none]))).toBeNull();
  });

  it("names the worst problem, not the first", () => {
    // `ops` sorts before nothing here; `suspended` is listed first on purpose.
    expect(orgProblem(org([suspended, healthy]))).toEqual({ label: "suspended", tone: "warn" });
    expect(orgProblem(org([suspended, broken]))?.tone).toBe("danger");
  });

  it("counts only the warehouses that share the worst problem", () => {
    const broken2 = { ...broken, workspace_id: "w-broken-2", workspace_name: "billing-2" };
    expect(orgProblem(org([suspended, broken, broken2]))).toEqual({
      label: "2 no account",
      tone: "danger"
    });
    // One broken and one suspended: the suspended one does not inflate the count.
    expect(orgProblem(org([suspended, broken]))).toEqual({ label: "no account", tone: "danger" });
  });
});

describe("groupByOrg", () => {
  it("folds workspaces by org id and counts the provisioned ones", () => {
    const other = row({ workspace_id: "w-b", org_id: "org-b", org_name: "Beta" });
    const orgs = groupByOrg([broken, other, none, healthy]);
    const acme = orgs.find((o) => o.key === "org-a");
    expect(acme?.workspaces.map((w) => w.workspace_name)).toEqual([
      "analytics",
      "billing",
      "scratch"
    ]);
    expect(acme?.provisioned).toBe(2);
    expect(orgs.find((o) => o.key === "org-b")?.provisioned).toBe(1);
  });

  it("keeps an org-less workspace findable under one named key", () => {
    const [org] = groupByOrg([row({ org_id: null, org_name: "" })]);
    expect(org.key).toBe(NO_ORG);
    expect(org.name).toBe("No organization");
  });
});

describe("orgsInOrder", () => {
  const zeta = row({ workspace_id: "w-z", org_id: "org-z", org_name: "zeta" });
  const alpha = row({ workspace_id: "w-a", org_id: "org-al", org_name: "Alpha" });
  const empty = row({ ...none, workspace_id: "w-e", org_id: "org-e", org_name: "Empty" });

  it("lists orgs with a warehouse first, each group alphabetical regardless of case", () => {
    const order = orgsInOrder([empty, zeta, alpha], "");
    expect(order.map((o) => [o.org.name, o.group])).toEqual([
      ["Alpha", PROVISIONED_GROUP],
      ["zeta", PROVISIONED_GROUP],
      ["Empty", UNPROVISIONED_GROUP]
    ]);
  });

  it("an org with one warehouse among unprovisioned workspaces is still provisioned", () => {
    const order = orgsInOrder([none, healthy], "");
    expect(order).toHaveLength(1);
    expect(order[0].group).toBe(PROVISIONED_GROUP);
  });

  it("counts a filtered org over all its workspaces, not just the matching ones", () => {
    // Filtering for the unprovisioned `scratch` must not move Acme to "No warehouse" or
    // drop the problem its broken warehouse carries.
    const [{ org, group }] = orgsInOrder([broken, none], "scratch");
    expect(group).toBe(PROVISIONED_GROUP);
    expect(org.workspaces).toHaveLength(2);
    expect(orgProblem(org)?.label).toBe("no account");
  });

  it("keeps an org when any of its workspaces matches the filter", () => {
    expect(orgsInOrder([zeta, alpha], "ZET").map((o) => o.org.name)).toEqual(["zeta"]);
    expect(orgsInOrder([healthy, broken], "billing")[0].org.workspaces).toHaveLength(2);
  });
});

describe("workspacesInOrder", () => {
  it("puts warehouses before the workspaces that have none", () => {
    const [org] = groupByOrg([none, healthy]);
    expect(workspacesInOrder(org).map((w) => [w.row.workspace_name, w.group])).toEqual([
      ["analytics", PROVISIONED_GROUP],
      ["scratch", UNPROVISIONED_GROUP]
    ]);
  });
});

describe("matchesQuery", () => {
  it("matches workspace, org, tenant and bucket, and an empty query matches all", () => {
    const r = row({ tenant_id: "acme_tenant", bucket: "oxy-lake" });
    for (const q of ["", "  ", "WS", "acme", "tenant", "lake"])
      expect(matchesQuery(r, q)).toBe(true);
    expect(matchesQuery(r, "nope")).toBe(false);
  });
});

describe("fleetSummary", () => {
  it("counts attention over provisioned warehouses only", () => {
    expect(fleetSummary([healthy, broken, suspended, none])).toEqual({
      provisioned: 3,
      total: 4,
      broken: 1,
      degraded: 1,
      attention: 2,
      unprovisioned: 1
    });
  });
});

describe("airhouseHref and airhousePath", () => {
  it("carries the filter and drops a workspace without an org", () => {
    expect(airhouseHref(null, null, "")).toBe("/admin/airhouse");
    expect(airhouseHref("org-a", "w-1", "acme")).toBe("/admin/airhouse?q=acme&org=org-a&ws=w-1");
    expect(airhouseHref(null, "w-1", "")).toBe("/admin/airhouse");
  });

  it("links every segment but the last", () => {
    const [org] = groupByOrg([healthy]);
    expect(airhousePath(null, null, "")).toEqual([{ label: "All warehouses" }]);
    expect(airhousePath(org, healthy, "")).toEqual([
      { label: "All warehouses", to: "/admin/airhouse" },
      { label: "Acme", to: "/admin/airhouse?org=org-a" },
      { label: "analytics" }
    ]);
  });
});
