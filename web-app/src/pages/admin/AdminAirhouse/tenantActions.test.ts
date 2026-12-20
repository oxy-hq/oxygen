import { describe, expect, it } from "vitest";
import type { AirhouseFleetRow } from "@/services/api/airhouseAdmin";
import { tenantActionsOf } from "./tenantActions";

function row(overrides: Partial<AirhouseFleetRow> = {}): AirhouseFleetRow {
  return {
    workspace_id: "ws",
    workspace_name: "Workspace",
    org_id: "org",
    org_name: "Org",
    status: "active",
    tenant_id: "tenant",
    bucket: "bucket",
    prefix: "",
    service_account_ready: true,
    sa_rotated_at: null,
    created_at: "2026-01-15T10:00:00Z",
    service_account_id: "sa-1",
    sa_created_at: "2026-01-15T10:00:00Z",
    bearer_max_role: "admin",
    bearer_max_ttl_secs: 86_400,
    ...overrides
  };
}

describe("tenantActionsOf", () => {
  it("offers only rotation to a healthy tenant", () => {
    expect(tenantActionsOf(row())).toEqual(["rotate"]);
  });

  it("offers only repair to an active tenant with no service account", () => {
    expect(tenantActionsOf(row({ service_account_ready: false }))).toEqual(["repair"]);
  });

  it("offers repair, and rotation if an account exists, to a failed tenant", () => {
    expect(tenantActionsOf(row({ status: "failed", service_account_ready: false }))).toEqual([
      "repair"
    ]);
    expect(tenantActionsOf(row({ status: "failed" }))).toEqual(["rotate", "repair"]);
  });

  it("offers nothing to a tenant being deleted", () => {
    expect(tenantActionsOf(row({ status: "pending_delete" }))).toEqual([]);
    const noAccount = row({ status: "pending_delete", service_account_ready: false });
    expect(tenantActionsOf(noAccount)).toEqual([]);
  });

  it("offers nothing to a workspace with no warehouse; provisioning is its own action", () => {
    expect(tenantActionsOf(row({ status: "none", service_account_ready: false }))).toEqual([]);
  });
});
