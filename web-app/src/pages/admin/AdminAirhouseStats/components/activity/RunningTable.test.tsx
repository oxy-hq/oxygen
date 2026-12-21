// @vitest-environment jsdom

import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ACME, POKEHOUSE, statement } from "../../monitorFixtures";

const { cancel, toast } = vi.hoisted(() => ({
  cancel: vi.fn(),
  toast: { success: vi.fn(), error: vi.fn() }
}));
vi.mock("@/hooks/api/airhouse/useAdminAirhouse", () => ({
  useCancelAirhouseStatement: () => ({ mutateAsync: cancel, isPending: false }),
  airhouseErrorMessage: (e: unknown, f: string) => (e instanceof Error ? e.message : f),
  airhouseErrorStatus: (e: unknown) => (e as { status?: number }).status
}));
vi.mock("sonner", () => ({ toast }));

import { RunningTable } from "./RunningTable";

const renderTable = (ui: React.ReactElement) => render(<MemoryRouter>{ui}</MemoryRouter>);

const rows = () => [
  { ...statement({ query_id: "q-1", pod: "dp-0", pod_address: "10.0.0.7:8080" }), ...POKEHOUSE },
  {
    ...statement({ query_id: "q-2", state: "queued", pod: "dp-1", pod_address: "10.0.0.8:8080" }),
    ...ACME
  }
];

const failure = (message: string, status: number) => Object.assign(new Error(message), { status });

beforeEach(() => {
  cancel.mockReset();
  toast.success.mockReset();
  toast.error.mockReset();
});
afterEach(cleanup);

describe("RunningTable cancel", () => {
  it("has a Cancel control on each running or queued row", () => {
    renderTable(<RunningTable rows={rows()} showTenant cancellable />);
    expect(screen.getAllByTestId("admin-airhouse-cancel")).toHaveLength(2);
  });

  it("has none where the table is not cancellable (the tenant page)", () => {
    renderTable(<RunningTable rows={rows()} showTenant={false} />);
    expect(screen.queryByTestId("admin-airhouse-cancel")).toBeNull();
  });

  it("has none on a row the server sent no pod address for", () => {
    const [first] = rows();
    renderTable(
      <RunningTable
        rows={[{ ...first, pod_address: undefined }, ...rows().slice(1)]}
        showTenant
        cancellable
      />
    );
    expect(screen.getAllByTestId("admin-airhouse-cancel")).toHaveLength(1);
  });

  it("confirms first, saying what a cancel does, and sends nothing until then", async () => {
    renderTable(<RunningTable rows={rows()} showTenant cancellable />);
    await userEvent.click(screen.getAllByTestId("admin-airhouse-cancel")[0]);
    expect(cancel).not.toHaveBeenCalled();
    const dialog = screen.getByTestId("admin-airhouse-cancel-dialog");
    expect(dialog.textContent).toContain("keeps its connection");
    expect(dialog.textContent).toContain("already committed stays committed");
    expect(within(dialog).getByTestId("admin-airhouse-cancel-target").textContent).toContain(
      "dp-0"
    );
  });

  it("sends the tenant and the pod's address of the row clicked", async () => {
    cancel.mockResolvedValue({});
    renderTable(<RunningTable rows={rows()} showTenant cancellable />);
    await userEvent.click(screen.getAllByTestId("admin-airhouse-cancel")[1]);
    await userEvent.click(screen.getByTestId("admin-airhouse-cancel-confirm"));
    expect(cancel).toHaveBeenCalledWith({ tenant: ACME.tenant_id, pod: "10.0.0.8:8080" });
    await waitFor(() => expect(toast.success).toHaveBeenCalledOnce());
    await waitFor(() => expect(screen.queryByTestId("admin-airhouse-cancel-dialog")).toBeNull());
  });

  it("keeps running when the operator backs out", async () => {
    renderTable(<RunningTable rows={rows()} showTenant cancellable />);
    await userEvent.click(screen.getAllByTestId("admin-airhouse-cancel")[0]);
    await userEvent.click(screen.getByTestId("admin-airhouse-cancel-keep"));
    expect(cancel).not.toHaveBeenCalled();
    await waitFor(() => expect(screen.queryByTestId("admin-airhouse-cancel-dialog")).toBeNull());
  });

  it("shows the server's reason in the dialog and a toast when a statement is gone", async () => {
    cancel.mockRejectedValue(failure("That statement is no longer running on this pod.", 404));
    renderTable(<RunningTable rows={rows()} showTenant cancellable />);
    await userEvent.click(screen.getAllByTestId("admin-airhouse-cancel")[0]);
    await userEvent.click(screen.getByTestId("admin-airhouse-cancel-confirm"));
    const error = await screen.findByTestId("admin-airhouse-cancel-error");
    expect(error.textContent).toBe("That statement is no longer running on this pod.");
    expect(toast.error).toHaveBeenCalledWith("That statement is no longer running on this pod.");
    // One statement gone says nothing about the others.
    await userEvent.click(screen.getByTestId("admin-airhouse-cancel-keep"));
    for (const button of screen.getAllByTestId("admin-airhouse-cancel")) {
      expect((button as HTMLButtonElement).disabled).toBe(false);
    }
  });

  it.each([
    [409, "This Airhouse has no monitoring token configured, so cancel is off."],
    [501, "This Airhouse version cannot cancel statements."]
  ])("disables every control with the reason once the server says %s", async (status, why) => {
    cancel.mockRejectedValue(failure(why, status));
    renderTable(<RunningTable rows={rows()} showTenant cancellable />);
    await userEvent.click(screen.getAllByTestId("admin-airhouse-cancel")[0]);
    await userEvent.click(screen.getByTestId("admin-airhouse-cancel-confirm"));
    await screen.findByTestId("admin-airhouse-cancel-error");
    await userEvent.click(screen.getByTestId("admin-airhouse-cancel-keep"));
    const buttons = screen.getAllByTestId("admin-airhouse-cancel") as HTMLButtonElement[];
    expect(buttons.every((b) => b.disabled)).toBe(true);
    expect(buttons[1].title).toBe(`Cancel is off: ${why}`);
  });

  it("does not disable the controls for a pod that is merely unreachable", async () => {
    cancel.mockRejectedValue(failure("Could not cancel on the pod: refused", 502));
    renderTable(<RunningTable rows={rows()} showTenant cancellable />);
    await userEvent.click(screen.getAllByTestId("admin-airhouse-cancel")[0]);
    await userEvent.click(screen.getByTestId("admin-airhouse-cancel-confirm"));
    await screen.findByTestId("admin-airhouse-cancel-error");
    await userEvent.click(screen.getByTestId("admin-airhouse-cancel-keep"));
    expect(screen.queryByTestId("admin-airhouse-cancel-off")).toBeNull();
  });

  it("still shows the empty state when nothing runs", () => {
    renderTable(<RunningTable rows={[]} showTenant cancellable />);
    expect(screen.getByTestId("admin-airhouse-monitor-running-empty")).toBeTruthy();
  });
});

describe("RunningTable progress", () => {
  const withProgress = (percent: number | undefined) => [
    {
      ...statement({
        query_id: "q-1",
        pod: "dp-0",
        pod_address: "10.0.0.7:8080",
        progress_percent: percent
      }),
      ...POKEHOUSE
    }
  ];

  it("shows how far a statement is beside its elapsed time", () => {
    renderTable(<RunningTable rows={withProgress(42.5)} showTenant cancellable />);
    const progress = screen.getByTestId("admin-airhouse-monitor-progress");
    expect(progress.textContent).toBe("43%");
    expect(progress.parentElement?.textContent).toBe("20.0 s43%");
  });

  it("shows nothing for a statement the engine gives no progress for, not 0%", () => {
    renderTable(<RunningTable rows={withProgress(undefined)} showTenant cancellable />);
    expect(screen.queryByTestId("admin-airhouse-monitor-progress")).toBeNull();
    expect(screen.queryByText("0%")).toBeNull();
  });

  it("shows a measured 0% as 0%", () => {
    renderTable(<RunningTable rows={withProgress(0)} showTenant cancellable />);
    expect(screen.getByTestId("admin-airhouse-monitor-progress").textContent).toBe("0%");
  });

  it("shows nothing for a value that is not a percentage", () => {
    for (const bad of [-1, 101, Number.NaN]) {
      renderTable(<RunningTable rows={withProgress(bad)} showTenant cancellable />);
      expect(screen.queryByTestId("admin-airhouse-monitor-progress"), String(bad)).toBeNull();
      cleanup();
    }
  });

  it("leaves Cancel where it was, on a row with progress", () => {
    renderTable(<RunningTable rows={withProgress(10)} showTenant cancellable />);
    expect(screen.getAllByTestId("admin-airhouse-cancel")).toHaveLength(1);
  });

  it("does not change what a row without progress shows", () => {
    renderTable(<RunningTable rows={rows()} showTenant cancellable />);
    expect(screen.queryByTestId("admin-airhouse-monitor-progress")).toBeNull();
  });
});
