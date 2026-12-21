// @vitest-environment jsdom

import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AirhouseFleetRow } from "@/services/api/airhouseAdmin";
import { CLEARED, type LimitValues, type TenantLimits } from "../limitsModel";

// No clock is read by the panel or the dialog (the server's `updated_at` is not shown), so
// no timer is pinned: every wait below is on a condition.
const { read, save, toast, saving } = vi.hoisted(() => ({
  read: vi.fn(),
  save: vi.fn(),
  toast: { success: vi.fn(), error: vi.fn() },
  saving: { pending: false }
}));
vi.mock("@/hooks/api/airhouse/useAdminAirhouse", () => ({
  useAirhouseLimits: () => read(),
  useSetAirhouseLimits: () => ({ mutateAsync: save, isPending: saving.pending }),
  airhouseErrorStatus: (e: unknown) => (e as { status?: number }).status,
  airhouseErrorMessage: (e: unknown, f: string) => (e instanceof Error ? e.message : f)
}));
vi.mock("sonner", () => ({ toast }));

import { AirhouseTenantLimits } from "./AirhouseTenantLimits";

const row: AirhouseFleetRow = {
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
  bearer_max_ttl_secs: 86_400
};

const vals = (c: number | null, t: number | null, r: number | null): LimitValues => ({
  max_concurrent_queries: c,
  query_timeout_secs: t,
  max_result_rows: r
});

const defaultsOnly = (): TenantLimits => ({
  tenant: "oxy-ws-1",
  overrides: CLEARED,
  default: vals(16, 300, 10_000_000),
  ceiling: vals(256, 300, 10_000_000),
  effective: vals(16, 300, 10_000_000),
  updated_at: null
});

const overridden = (): TenantLimits => ({
  ...defaultsOnly(),
  overrides: vals(2, null, 500),
  effective: vals(2, 300, 500),
  updated_at: "2026-12-20T09:30:00Z"
});

const answer = (data: TenantLimits) =>
  read.mockReturnValue({ data, isPending: false, isError: false, error: null });
const fail = (status: number | undefined, message: string) =>
  read.mockReturnValue({
    data: undefined,
    isPending: false,
    isError: true,
    isFetching: false,
    error: Object.assign(new Error(message), { status }),
    refetch: vi.fn()
  });

const t = (id: string) => screen.getByTestId(id);
const input = (key: string) => t(`admin-airhouse-limit-input-${key}`) as HTMLInputElement;

beforeEach(() => {
  read.mockReset();
  save.mockReset();
  toast.success.mockReset();
  toast.error.mockReset();
  saving.pending = false;
});
afterEach(cleanup);

describe("the panel", () => {
  it("says the limits are being read while they are", () => {
    read.mockReturnValue({ data: undefined, isPending: true, isError: false });
    render(<AirhouseTenantLimits row={row} />);
    expect(t("admin-airhouse-limits-loading")).toBeTruthy();
    expect((t("admin-airhouse-limits-edit") as HTMLButtonElement).disabled).toBe(true);
  });

  it("shows each limit with its unit, and the server's default as a default", () => {
    answer(defaultsOnly());
    render(<AirhouseTenantLimits row={row} />);
    expect(t("admin-airhouse-limit-max_concurrent_queries").textContent).toContain("16 statements");
    expect(t("admin-airhouse-limit-query_timeout_secs").textContent).toContain("300 seconds");
    expect(t("admin-airhouse-limit-max_result_rows").textContent).toContain("10,000,000 rows");
    for (const key of ["max_concurrent_queries", "query_timeout_secs", "max_result_rows"]) {
      expect(t(`admin-airhouse-limit-${key}`).getAttribute("data-source")).toBe("default");
      expect(t(`admin-airhouse-limit-${key}-source`).textContent).toBe("default");
    }
  });

  it("marks only the overridden limits as overrides, and shows what applies now", () => {
    answer(overridden());
    render(<AirhouseTenantLimits row={row} />);
    expect(t("admin-airhouse-limit-max_concurrent_queries").getAttribute("data-source")).toBe(
      "override"
    );
    expect(t("admin-airhouse-limit-max_concurrent_queries").textContent).toContain("2 statements");
    expect(t("admin-airhouse-limit-query_timeout_secs").getAttribute("data-source")).toBe(
      "default"
    );
    expect(t("admin-airhouse-limit-max_result_rows-source").textContent).toBe("override");
    expect(t("admin-airhouse-limit-max_result_rows").textContent).toContain("500 rows");
  });

  it("shows an unlimited default as unlimited", () => {
    answer({ ...defaultsOnly(), effective: CLEARED, default: CLEARED });
    render(<AirhouseTenantLimits row={row} />);
    expect(t("admin-airhouse-limit-max_result_rows").textContent).toContain("unlimited");
  });

  it("on an Airhouse with no limits route: the sentence, and the control disabled", () => {
    fail(501, "This Airhouse version has no per-tenant limits.");
    render(<AirhouseTenantLimits row={row} />);
    expect(t("admin-airhouse-limits-no-route").textContent).toBe(
      "This Airhouse version has no per-tenant limits."
    );
    expect((t("admin-airhouse-limits-edit") as HTMLButtonElement).disabled).toBe(true);
    expect(screen.queryByTestId("admin-airhouse-limits-error")).toBeNull();
  });

  it("when Airhouse cannot be reached: the server's reason, a retry, the control disabled", async () => {
    const refetch = vi.fn();
    read.mockReturnValue({
      data: undefined,
      isPending: false,
      isError: true,
      isFetching: false,
      error: Object.assign(new Error("Could not reach Airhouse: connection refused"), {
        status: 502
      }),
      refetch
    });
    render(<AirhouseTenantLimits row={row} />);
    expect(t("admin-airhouse-limits-error").getAttribute("data-failure")).toBe("unreachable");
    expect(t("admin-airhouse-limits-error-text").textContent).toContain("connection refused");
    expect(screen.queryByTestId("admin-airhouse-limits-no-route")).toBeNull();
    expect((t("admin-airhouse-limits-edit") as HTMLButtonElement).disabled).toBe(true);
    await userEvent.click(t("admin-airhouse-limits-retry"));
    expect(refetch).toHaveBeenCalledOnce();
  });

  it("a deployment with no Airhouse configured is an error with its words, not 'no route'", () => {
    fail(503, "Airhouse is not configured on this deployment");
    render(<AirhouseTenantLimits row={row} />);
    expect(t("admin-airhouse-limits-error").getAttribute("data-failure")).toBe("not-configured");
    expect(t("admin-airhouse-limits-error-text").textContent).toContain("not configured");
  });

  it("a long failure is clamped and opens in full on a click", async () => {
    const long = `Could not reach Airhouse: ${"x".repeat(400)}`;
    fail(502, long);
    render(<AirhouseTenantLimits row={row} />);
    const text = t("admin-airhouse-limits-error-text");
    expect(text.className).toContain("line-clamp-2");
    await userEvent.click(text);
    expect(text.className).not.toContain("line-clamp-2");
    expect(text.textContent).toBe(long);
  });
});

describe("the edit dialog", () => {
  const open = async () => {
    await userEvent.click(t("admin-airhouse-limits-edit"));
    return t("admin-airhouse-limits-dialog");
  };

  it("says what happens when it saves, in the sentence the engine's behaviour supports", async () => {
    answer(defaultsOnly());
    render(<AirhouseTenantLimits row={row} />);
    await open();
    expect(t("admin-airhouse-limits-applies").textContent).toBe(
      "Applies to new statements within about 15 seconds. Running statements keep the limits they started with."
    );
  });

  it("starts from the stored override, with the default as the placeholder and the bounds as help", async () => {
    answer(overridden());
    render(<AirhouseTenantLimits row={row} />);
    await open();
    expect(input("max_concurrent_queries").value).toBe("2");
    expect(input("query_timeout_secs").value).toBe("");
    expect(input("query_timeout_secs").placeholder).toBe("300");
    expect(input("max_result_rows").value).toBe("500");
    expect(t("admin-airhouse-limit-help-max_concurrent_queries").textContent).toContain(
      "default, 16 statements"
    );
    expect(t("admin-airhouse-limit-help-max_concurrent_queries").textContent).toContain(
      "1 to 256 statements"
    );
    expect(t("admin-airhouse-limit-help-query_timeout_secs").textContent).toContain(
      "1 to 300 seconds"
    );
  });

  it("opens with Save off: nothing has changed", async () => {
    answer(overridden());
    render(<AirhouseTenantLimits row={row} />);
    await open();
    expect((t("admin-airhouse-limits-save") as HTMLButtonElement).disabled).toBe(true);
  });

  it("flags a bad value in place, with the bound, and keeps Save off", async () => {
    answer(defaultsOnly());
    render(<AirhouseTenantLimits row={row} />);
    await open();
    await userEvent.type(input("max_concurrent_queries"), "999");
    expect(t("admin-airhouse-limit-error-max_concurrent_queries").textContent).toBe(
      "At most 256 on this Airhouse."
    );
    expect(input("max_concurrent_queries").getAttribute("aria-invalid")).toBe("true");
    expect((t("admin-airhouse-limits-save") as HTMLButtonElement).disabled).toBe(true);
    await userEvent.type(input("query_timeout_secs"), "abc");
    expect(t("admin-airhouse-limit-error-query_timeout_secs").textContent).toBe(
      "Whole numbers only."
    );
    await userEvent.type(input("max_result_rows"), "0");
    expect(t("admin-airhouse-limit-error-max_result_rows").textContent).toContain("At least 1");
    expect(save).not.toHaveBeenCalled();
  });

  it("clears the flag when the value is fixed, and Save turns on", async () => {
    answer(defaultsOnly());
    render(<AirhouseTenantLimits row={row} />);
    await open();
    await userEvent.type(input("max_concurrent_queries"), "999");
    await userEvent.clear(input("max_concurrent_queries"));
    await userEvent.type(input("max_concurrent_queries"), "8");
    expect(screen.queryByTestId("admin-airhouse-limit-error-max_concurrent_queries")).toBeNull();
    expect((t("admin-airhouse-limits-save") as HTMLButtonElement).disabled).toBe(false);
  });

  it("saves exactly the typed values, empty fields as null, then toasts and closes", async () => {
    answer(defaultsOnly());
    save.mockResolvedValue(overridden());
    render(<AirhouseTenantLimits row={row} />);
    await open();
    await userEvent.type(input("max_concurrent_queries"), "2");
    await userEvent.type(input("max_result_rows"), "5,000");
    await userEvent.click(t("admin-airhouse-limits-save"));
    expect(save).toHaveBeenCalledExactlyOnceWith({
      max_concurrent_queries: 2,
      query_timeout_secs: null,
      max_result_rows: 5000
    });
    await waitFor(() => expect(toast.success).toHaveBeenCalledOnce());
    await waitFor(() => expect(screen.queryByTestId("admin-airhouse-limits-dialog")).toBeNull());
  });

  it("submits on Enter as it does on Save", async () => {
    answer(defaultsOnly());
    save.mockResolvedValue(overridden());
    render(<AirhouseTenantLimits row={row} />);
    await open();
    await userEvent.type(input("query_timeout_secs"), "60{Enter}");
    expect(save).toHaveBeenCalledExactlyOnceWith({
      max_concurrent_queries: null,
      query_timeout_secs: 60,
      max_result_rows: null
    });
  });

  it("does not submit on Enter when nothing has changed", async () => {
    answer(overridden());
    render(<AirhouseTenantLimits row={row} />);
    await open();
    await userEvent.type(input("query_timeout_secs"), "{Enter}");
    expect(save).not.toHaveBeenCalled();
  });

  it("does not submit on Enter while a field is wrong", async () => {
    answer(defaultsOnly());
    render(<AirhouseTenantLimits row={row} />);
    await open();
    await userEvent.type(input("query_timeout_secs"), "9999{Enter}");
    expect(save).not.toHaveBeenCalled();
  });

  it("shows the server's reason and keeps the dialog open and the typing when a save fails", async () => {
    answer(defaultsOnly());
    save.mockRejectedValue(
      new Error("max_result_rows must be at most 5000, this deployment's own limit (got 9000)")
    );
    render(<AirhouseTenantLimits row={row} />);
    await open();
    await userEvent.type(input("max_result_rows"), "9000");
    await userEvent.click(t("admin-airhouse-limits-save"));
    await waitFor(() =>
      expect(t("admin-airhouse-limits-save-error").textContent).toContain(
        "this deployment's own limit"
      )
    );
    expect(t("admin-airhouse-limits-dialog")).toBeTruthy();
    expect(input("max_result_rows").value).toBe("9000");
    expect(toast.success).not.toHaveBeenCalled();
  });

  it("Clear overrides sends three nulls and is off when there is nothing to clear", async () => {
    answer(defaultsOnly());
    const { unmount } = render(<AirhouseTenantLimits row={row} />);
    await open();
    expect((t("admin-airhouse-limits-clear") as HTMLButtonElement).disabled).toBe(true);
    unmount();
    cleanup();

    answer(overridden());
    save.mockResolvedValue(defaultsOnly());
    render(<AirhouseTenantLimits row={row} />);
    await open();
    await userEvent.click(t("admin-airhouse-limits-clear"));
    expect(save).toHaveBeenCalledExactlyOnceWith({
      max_concurrent_queries: null,
      query_timeout_secs: null,
      max_result_rows: null
    });
    await waitFor(() =>
      expect(toast.success).toHaveBeenCalledWith("Overrides cleared for Pokehouse")
    );
  });

  it("clearing every field and saving sends the same three nulls", async () => {
    answer(overridden());
    save.mockResolvedValue(defaultsOnly());
    render(<AirhouseTenantLimits row={row} />);
    await open();
    await userEvent.clear(input("max_concurrent_queries"));
    await userEvent.clear(input("max_result_rows"));
    await userEvent.click(t("admin-airhouse-limits-save"));
    expect(save).toHaveBeenCalledExactlyOnceWith(CLEARED);
  });

  it("disables every control and says Saving while the save is in flight", async () => {
    answer(overridden());
    saving.pending = true;
    render(<AirhouseTenantLimits row={row} />);
    await open();
    const dialog = within(t("admin-airhouse-limits-dialog"));
    expect(dialog.getByTestId("admin-airhouse-limits-save").textContent).toBe("Saving…");
    for (const id of [
      "admin-airhouse-limits-save",
      "admin-airhouse-limits-clear",
      "admin-airhouse-limits-cancel"
    ]) {
      expect((dialog.getByTestId(id) as HTMLButtonElement).disabled, id).toBe(true);
    }
  });

  it("Cancel closes without saving, and the next opening starts from what is stored", async () => {
    answer(defaultsOnly());
    render(<AirhouseTenantLimits row={row} />);
    await open();
    await userEvent.type(input("max_concurrent_queries"), "7");
    await userEvent.click(t("admin-airhouse-limits-cancel"));
    expect(screen.queryByTestId("admin-airhouse-limits-dialog")).toBeNull();
    expect(save).not.toHaveBeenCalled();
    await open();
    expect(input("max_concurrent_queries").value).toBe("");
  });
});
