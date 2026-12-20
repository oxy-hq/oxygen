// @vitest-environment jsdom

import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AirhouseFleetRow } from "@/services/api/airhouseAdmin";

const { rotate, repair, toast } = vi.hoisted(() => ({
  rotate: vi.fn(),
  repair: vi.fn(),
  toast: { success: vi.fn(), error: vi.fn() }
}));
vi.mock("@/hooks/api/airhouse/useAdminAirhouse", () => ({
  useRotateAirhouseServiceAccount: () => ({ mutateAsync: rotate, isPending: false }),
  useProvisionAirhouseTenant: () => ({ mutateAsync: repair, isPending: false }),
  airhouseErrorMessage: (e: unknown, f: string) => (e instanceof Error ? e.message : f)
}));
vi.mock("sonner", () => ({ toast }));

import { AirhouseTenantActions } from "./AirhouseTenantActions";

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

beforeEach(() => {
  rotate.mockReset();
  repair.mockReset();
  toast.success.mockReset();
  toast.error.mockReset();
});
afterEach(cleanup);

describe("AirhouseTenantActions", () => {
  it("offers Rotate alone for a healthy tenant", () => {
    render(<AirhouseTenantActions row={row()} />);
    expect(screen.getByTestId("admin-airhouse-rotate")).toBeTruthy();
    expect(screen.queryByTestId("admin-airhouse-repair")).toBeNull();
  });

  it("offers Repair alone for a broken tenant", () => {
    render(<AirhouseTenantActions row={row({ service_account_ready: false })} />);
    expect(screen.getByTestId("admin-airhouse-repair")).toBeTruthy();
    expect(screen.queryByTestId("admin-airhouse-rotate")).toBeNull();
  });

  it("renders nothing for a tenant being deleted", () => {
    render(<AirhouseTenantActions row={row({ status: "pending_delete" })} />);
    expect(screen.queryByTestId("admin-airhouse-tenant-actions")).toBeNull();
  });

  it("rotates only after the confirm, and says so", async () => {
    rotate.mockResolvedValue({});
    render(<AirhouseTenantActions row={row()} />);
    await userEvent.click(screen.getByTestId("admin-airhouse-rotate"));
    expect(rotate).not.toHaveBeenCalled();
    expect(screen.getByTestId("admin-airhouse-rotate-dialog").textContent).toContain(
      "run it again"
    );

    await userEvent.click(screen.getByTestId("admin-airhouse-rotate-confirm"));
    expect(rotate).toHaveBeenCalledOnce();
    await waitFor(() => expect(toast.success).toHaveBeenCalledOnce());
    await waitFor(() => expect(screen.queryByTestId("admin-airhouse-rotate-dialog")).toBeNull());
  });

  it("shows the server's reason and keeps the dialog open when a rotation fails", async () => {
    rotate.mockRejectedValue(new Error("airhouse said no"));
    render(<AirhouseTenantActions row={row()} />);
    await userEvent.click(screen.getByTestId("admin-airhouse-rotate"));
    await userEvent.click(screen.getByTestId("admin-airhouse-rotate-confirm"));
    await waitFor(() => expect(toast.error).toHaveBeenCalledWith("airhouse said no"));
    expect(screen.getByTestId("admin-airhouse-rotate-dialog")).toBeTruthy();
  });

  it("repairs after the confirm", async () => {
    repair.mockResolvedValue({});
    render(<AirhouseTenantActions row={row({ status: "failed", service_account_ready: false })} />);
    await userEvent.click(screen.getByTestId("admin-airhouse-repair"));
    expect(repair).not.toHaveBeenCalled();
    await userEvent.click(screen.getByTestId("admin-airhouse-repair-confirm"));
    expect(repair).toHaveBeenCalledOnce();
    await waitFor(() => expect(toast.success).toHaveBeenCalledOnce());
  });

  it("shows the server's reason when a repair is refused", async () => {
    repair.mockRejectedValue(new Error("tenant is being deleted"));
    render(<AirhouseTenantActions row={row({ status: "failed" })} />);
    await userEvent.click(screen.getByTestId("admin-airhouse-repair"));
    await userEvent.click(screen.getByTestId("admin-airhouse-repair-confirm"));
    await waitFor(() => expect(toast.error).toHaveBeenCalledWith("tenant is being deleted"));
  });
});
