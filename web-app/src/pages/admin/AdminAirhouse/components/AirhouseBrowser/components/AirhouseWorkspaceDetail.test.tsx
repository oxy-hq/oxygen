// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { AirhouseFleetRow } from "@/services/api/airhouseAdmin";

vi.mock("@/hooks/api/airhouse/useAdminAirhouse", () => ({
  useAirhouseLimits: () => ({ isPending: true, isError: false, data: undefined }),
  useSetAirhouseLimits: () => ({ mutateAsync: vi.fn(), isPending: false }),
  useAirhouseDiagnosis: () => ({ isPending: true, isError: false, data: undefined }),
  useSetAirhouseDiagnosis: () => ({ mutateAsync: vi.fn(), isPending: false }),
  useAirhouseMaintenance: () => ({ isPending: true, isError: false, data: undefined }),
  useChangeAirhouseMaintenance: () => ({ mutateAsync: vi.fn(), isPending: false }),
  useRotateAirhouseServiceAccount: () => ({ mutateAsync: vi.fn(), isPending: false }),
  useProvisionAirhouseTenant: () => ({ mutateAsync: vi.fn(), isPending: false }),
  airhouseErrorStatus: () => undefined,
  airhouseErrorMessage: (_e: unknown, f: string) => f
}));

import { AirhouseWorkspaceDetail } from "./AirhouseWorkspaceDetail";

const row = (over: Partial<AirhouseFleetRow> = {}): AirhouseFleetRow => ({
  workspace_id: "w-1",
  workspace_name: "Pokehouse",
  org_id: "org-1",
  org_name: "Pokehouse HQ",
  status: "active",
  tenant_id: "oxy-ws-1",
  bucket: "lake",
  prefix: "ws/1",
  service_account_ready: true,
  sa_rotated_at: null,
  created_at: "2026-01-04T00:00:00Z",
  service_account_id: "sa-1",
  sa_created_at: "2026-01-04T00:00:00Z",
  bearer_max_role: "admin",
  bearer_max_ttl_secs: 86_400,
  ...over
});

afterEach(cleanup);

describe("the facts panel's query limits", () => {
  it("is part of a provisioned warehouse's detail", () => {
    render(<AirhouseWorkspaceDetail row={row()} />);
    expect(screen.getByTestId("admin-airhouse-limits")).toBeTruthy();
  });

  it("is absent for a warehouse being removed: there is nothing to limit", () => {
    render(<AirhouseWorkspaceDetail row={row({ status: "pending_delete" })} />);
    expect(screen.queryByTestId("admin-airhouse-limits")).toBeNull();
  });

  it("sits beside the diagnosis logs, which a warehouse being removed does not have", () => {
    render(<AirhouseWorkspaceDetail row={row()} />);
    expect(screen.getByTestId("admin-airhouse-diagnosis")).toBeTruthy();
    cleanup();
    render(<AirhouseWorkspaceDetail row={row({ status: "pending_delete" })} />);
    expect(screen.queryByTestId("admin-airhouse-diagnosis")).toBeNull();
  });

  it("sits beside the maintenance control, which a warehouse being removed does not have", () => {
    render(<AirhouseWorkspaceDetail row={row()} />);
    expect(screen.getByTestId("admin-airhouse-maintenance")).toBeTruthy();
    cleanup();
    render(<AirhouseWorkspaceDetail row={row({ status: "pending_delete" })} />);
    expect(screen.queryByTestId("admin-airhouse-maintenance")).toBeNull();
  });

  it("is absent for a workspace with no warehouse", () => {
    render(<AirhouseWorkspaceDetail row={row({ status: "none", tenant_id: "" })} />);
    expect(screen.queryByTestId("admin-airhouse-limits")).toBeNull();
    expect(screen.getByTestId("admin-airhouse-workspace-detail-none")).toBeTruthy();
  });
});
