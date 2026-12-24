// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AirhouseFleetRow } from "@/services/api/airhouseAdmin";
import type { TenantMaintenance } from "../maintenanceModel";

// The only clock read is "is the end in the future"; the ends below are decades either side.
const { read, mutate, toast } = vi.hoisted(() => ({
  read: vi.fn(),
  mutate: vi.fn(),
  toast: { success: vi.fn(), error: vi.fn() }
}));
vi.mock("@/hooks/api/airhouse/useAdminAirhouse", () => ({
  useAirhouseMaintenance: () => read(),
  useChangeAirhouseMaintenance: () => ({ mutateAsync: mutate, isPending: false }),
  airhouseErrorStatus: (e: unknown) => (e as { status?: number }).status,
  airhouseErrorMessage: (e: unknown, f: string) => (e instanceof Error ? e.message : f)
}));
vi.mock("sonner", () => ({ toast }));

import { AirhouseTenantMaintenance } from "./AirhouseTenantMaintenance";

const row = { workspace_id: "w-1", workspace_name: "Pokehouse" } as AirhouseFleetRow;

const running: TenantMaintenance = {
  tenant: "oxy-ws-1",
  paused: false,
  reason: null,
  paused_by: null,
  paused_at: null,
  paused_until: null,
  run_requested_at: null
};
const paused: TenantMaintenance = {
  ...running,
  paused: true,
  reason: "incident 42",
  paused_by: "ada@oxy.tech",
  paused_at: "2026-12-23T09:30:00Z",
  paused_until: "2099-01-01T18:00:00Z"
};

const answer = (data: TenantMaintenance) =>
  read.mockReturnValue({ data, isPending: false, isError: false, error: null });
const fail = (status: number, message: string) =>
  read.mockReturnValue({
    data: undefined,
    isPending: false,
    isError: true,
    isFetching: false,
    error: Object.assign(new Error(message), { status }),
    refetch: vi.fn()
  });

const t = (id: string) => screen.getByTestId(`admin-airhouse-maintenance-${id}`);
const gone = (id: string) => screen.queryByTestId(`admin-airhouse-maintenance-${id}`) === null;
const button = (id: string) => t(id) as HTMLButtonElement;

beforeEach(() => {
  read.mockReset();
  mutate.mockReset();
  toast.success.mockReset();
  toast.error.mockReset();
});
afterEach(cleanup);

describe("the maintenance section", () => {
  it("shows a running tenant with pause and run first", () => {
    answer(running);
    render(<AirhouseTenantMaintenance row={row} />);
    expect(t("state").getAttribute("data-state")).toBe("running");
    expect(button("pause").disabled).toBe(false);
    expect(button("run").disabled).toBe(false);
    expect(gone("resume")).toBe(true);
    expect(t("note").textContent).toContain("does not stop work already running");
    expect(t("note").textContent).toContain("starts nothing now");
  });

  it("shows who paused it, why and until when, and offers only resume", () => {
    answer(paused);
    render(<AirhouseTenantMaintenance row={row} />);
    expect(t("state").textContent).toBe("Paused by ada@oxy.tech until 2099-01-01 18:00 UTC.");
    expect(t("reason").textContent).toBe("incident 42");
    expect(button("run").disabled).toBe(true);
    expect(gone("pause")).toBe(true);
    expect(t("note").textContent).toContain("Resume first");
  });

  it("says a pause with no end lasts until someone resumes it", () => {
    answer({ ...paused, paused_until: null });
    render(<AirhouseTenantMaintenance row={row} />);
    expect(t("state").textContent).toContain("until someone resumes it");
  });

  it("shows a run request that is still waiting", () => {
    answer({ ...running, run_requested_at: "2026-12-23T09:30:00Z" });
    render(<AirhouseTenantMaintenance row={row} />);
    expect(t("run-requested").textContent).toContain("2026-12-23 09:30 UTC");
  });

  it("says an Airhouse build without the route is not available, with nothing to press", () => {
    fail(501, "Not available on this Airhouse build.");
    render(<AirhouseTenantMaintenance row={row} />);
    expect(t("no-route").textContent).toBe("Not available on this Airhouse build.");
    expect(gone("error")).toBe(true);
    expect(button("pause").disabled).toBe(true);
    expect(button("run").disabled).toBe(true);
  });

  it("shows another failed read as an error with a retry", () => {
    fail(502, "Could not reach Airhouse: down");
    render(<AirhouseTenantMaintenance row={row} />);
    expect(t("error").textContent).toContain("Could not reach Airhouse: down");
    expect(button("retry").disabled).toBe(false);
  });

  it("resumes in one step", async () => {
    answer(paused);
    mutate.mockResolvedValue(running);
    render(<AirhouseTenantMaintenance row={row} />);
    await userEvent.click(button("resume"));
    expect(mutate).toHaveBeenCalledExactlyOnceWith({ paused: false });
    await waitFor(() => expect(toast.success).toHaveBeenCalled());
  });

  it("asks to run first in one step", async () => {
    answer(running);
    mutate.mockResolvedValue(running);
    render(<AirhouseTenantMaintenance row={row} />);
    await userEvent.click(button("run"));
    expect(mutate).toHaveBeenCalledExactlyOnceWith("run");
  });

  it("says to resume first when the tenant was paused meanwhile", async () => {
    answer(running);
    mutate.mockRejectedValue(new Error("Paused, resume first."));
    render(<AirhouseTenantMaintenance row={row} />);
    await userEvent.click(button("run"));
    await waitFor(() => expect(toast.error).toHaveBeenCalledWith("Paused, resume first."));
    expect(toast.success).not.toHaveBeenCalled();
  });
});

describe("the pause form", () => {
  const open = async () => {
    answer(running);
    render(<AirhouseTenantMaintenance row={row} />);
    await userEvent.click(button("pause"));
  };
  const until = (value: string) => fireEvent.change(t("until-input"), { target: { value } });

  it("requires a reason", async () => {
    await open();
    expect(button("submit").disabled).toBe(true);
    await userEvent.type(t("reason-input"), "   ");
    expect(button("submit").disabled).toBe(true);
    await userEvent.type(t("reason-input"), "incident 42");
    expect(button("submit").disabled).toBe(false);
  });

  it("sends the trimmed reason and no end", async () => {
    mutate.mockResolvedValue(paused);
    await open();
    await userEvent.type(t("reason-input"), " incident 42 {Enter}");
    expect(mutate).toHaveBeenCalledExactlyOnceWith({ paused: true, reason: "incident 42" });
    await waitFor(() => expect(gone("dialog")).toBe(true));
  });

  it("sends an end in the future as an instant, and refuses one in the past", async () => {
    mutate.mockResolvedValue(paused);
    await open();
    await userEvent.type(t("reason-input"), "r");
    until("2001-01-01T00:00");
    expect(t("until-error").textContent).toBe("Pick a time in the future.");
    expect(button("submit").disabled).toBe(true);
    until("2099-01-01T18:00");
    await userEvent.click(button("submit"));
    expect(mutate).toHaveBeenCalledExactlyOnceWith({
      paused: true,
      reason: "r",
      paused_until: new Date("2099-01-01T18:00").toISOString()
    });
  });

  it("keeps the form and shows why when the pause is refused", async () => {
    mutate.mockRejectedValue(new Error("Could not reach Airhouse: down"));
    await open();
    await userEvent.type(t("reason-input"), "r{Enter}");
    await waitFor(() => expect(t("save-error").textContent).toContain("down"));
    expect(t("dialog")).toBeTruthy();
  });
});
