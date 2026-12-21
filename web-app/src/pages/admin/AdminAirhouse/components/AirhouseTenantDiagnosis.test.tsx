// @vitest-environment jsdom

import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AirhouseFleetRow } from "@/services/api/airhouseAdmin";
import type { Diagnosis, DiagnosisState, PodDiagnosis } from "../diagnosisModel";

// Nothing here reads the clock: the time left is the server's `remaining_seconds`, and
// `until` is printed as it was sent. Every wait below is on a condition.
const { read, set, toast, setting } = vi.hoisted(() => ({
  read: vi.fn(),
  set: vi.fn(),
  toast: { success: vi.fn(), error: vi.fn() },
  setting: { pending: false }
}));
vi.mock("@/hooks/api/airhouse/useAdminAirhouse", () => ({
  useAirhouseDiagnosis: () => read(),
  useSetAirhouseDiagnosis: () => ({ mutateAsync: set, isPending: setting.pending }),
  airhouseErrorStatus: (e: unknown) => (e as { status?: number }).status,
  airhouseErrorMessage: (e: unknown, f: string) => (e instanceof Error ? e.message : f)
}));
vi.mock("sonner", () => ({ toast }));

import { AirhouseTenantDiagnosis } from "./AirhouseTenantDiagnosis";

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

const pod = (outcome: PodDiagnosis["outcome"], over: Partial<PodDiagnosis> = {}): PodDiagnosis => ({
  pod: "dp-0",
  pod_address: "10.0.0.7:8080",
  outcome,
  ...over
});

const diagnosis = (state: DiagnosisState, over: Partial<Diagnosis> = {}): Diagnosis => ({
  tenant: "oxy-ws-1",
  state,
  default_minutes: 5,
  max_minutes: 30,
  log_target: "airhouse::diagnostics",
  pods: [pod(state === "no_pods" ? "off" : state)],
  ...over
});

const ON = diagnosis("on", {
  until: "2026-12-21T09:15:00Z",
  remaining_seconds: 212,
  pods: [pod("on", { until: "2026-12-21T09:15:00Z", remaining_seconds: 212 })]
});

const answer = (data: Diagnosis) =>
  read.mockReturnValue({ data, isPending: false, isError: false, error: null });
const t = (id: string) => screen.getByTestId(id);
const q = (id: string) => screen.queryByTestId(id);

beforeEach(() => {
  read.mockReset();
  set.mockReset();
  toast.success.mockReset();
  toast.error.mockReset();
  setting.pending = false;
});
afterEach(cleanup);

describe("what the panel says", () => {
  it("is reading while it reads, with the control not yet usable", () => {
    read.mockReturnValue({ data: undefined, isPending: true, isError: false });
    render(<AirhouseTenantDiagnosis row={row} />);
    expect(t("admin-airhouse-diagnosis-loading")).toBeTruthy();
    expect((t("admin-airhouse-diagnosis-on") as HTMLButtonElement).disabled).toBe(true);
  });

  it("off: says off, offers Turn on and no Turn off", () => {
    answer(diagnosis("off"));
    render(<AirhouseTenantDiagnosis row={row} />);
    expect(t("admin-airhouse-diagnosis-state").textContent).toBe("Off");
    expect(t("admin-airhouse-diagnosis-state").getAttribute("data-state")).toBe("off");
    expect(t("admin-airhouse-diagnosis-on").textContent).toBe("Turn on");
    expect(q("admin-airhouse-diagnosis-off")).toBeNull();
    expect(q("admin-airhouse-diagnosis-until")).toBeNull();
  });

  it("off: shows no time even when a pod sent a stale one", () => {
    answer(diagnosis("off", { until: "2026-12-21T09:15:00Z", remaining_seconds: 212 }));
    render(<AirhouseTenantDiagnosis row={row} />);
    expect(q("admin-airhouse-diagnosis-until")).toBeNull();
    expect(t("admin-airhouse-diagnosis-state").textContent).toBe("Off");
  });

  it("on: says until when and how long is left, and offers Turn off and Restart", () => {
    answer(ON);
    render(<AirhouseTenantDiagnosis row={row} />);
    expect(t("admin-airhouse-diagnosis-state").getAttribute("data-state")).toBe("on");
    expect(t("admin-airhouse-diagnosis-until").textContent).toBe(
      ", until 09:15:00 UTC, 4 min left"
    );
    expect(t("admin-airhouse-diagnosis-on").textContent).toBe("Restart");
    expect(t("admin-airhouse-diagnosis-off")).toBeTruthy();
  });

  it("says in one line where the logs go", () => {
    answer(diagnosis("off"));
    render(<AirhouseTenantDiagnosis row={row} />);
    expect(t("admin-airhouse-diagnosis-where").textContent).toContain("airhouse::diagnostics");
    expect(t("admin-airhouse-diagnosis-where").textContent).toContain("log pipeline");
  });

  it("lists what each pod said", () => {
    answer(
      diagnosis("on", {
        pods: [
          pod("on"),
          pod("idle", { pod: "dp-1", pod_address: "10.0.0.8:8080" }),
          pod("unsupported", { pod: "dp-2", pod_address: "10.0.0.9:8080" })
        ]
      })
    );
    render(<AirhouseTenantDiagnosis row={row} />);
    expect(t("admin-airhouse-diagnosis-pods").textContent).toBe(
      "dp-0 on, dp-1 idle, dp-2 unsupported"
    );
  });

  it.each([
    ["idle", "idle", "Run a query first"],
    ["unsupported", "unsupported", "This engine version cannot do this."],
    ["forbidden", "forbidden", "AIRHOUSE_MONITORING_TOKEN"],
    ["rejected", "rejected", "same value"],
    ["unavailable", "unavailable", "503"],
    ["unreachable", "unreachable", "No pod answered."],
    ["failed", "failed", "refused"],
    ["no_pods", "no_pods", "does not know where"]
  ] as const)("%s: its own sentence, not an error", (state, attr, words) => {
    answer(diagnosis(state));
    render(<AirhouseTenantDiagnosis row={row} />);
    const line = t("admin-airhouse-diagnosis-state");
    expect(line.getAttribute("data-state")).toBe(attr);
    expect(line.textContent).toContain(words);
    expect(q("admin-airhouse-diagnosis-error")).toBeNull();
  });

  it("shows a pod's own words for an answer it has no sentence for", () => {
    answer(
      diagnosis("failed", { pods: [pod("failed", { message: "Airhouse answered 500: boom" })] })
    );
    render(<AirhouseTenantDiagnosis row={row} />);
    expect(t("admin-airhouse-diagnosis-pod-message").textContent).toContain("boom");
  });

  it("a request that failed is an alert with Try again, and the failure named", () => {
    read.mockReturnValue({
      data: undefined,
      isPending: false,
      isError: true,
      isFetching: false,
      error: Object.assign(new Error("This workspace has no Airhouse tenant yet."), {
        status: 404
      }),
      refetch: vi.fn()
    });
    render(<AirhouseTenantDiagnosis row={row} />);
    expect(t("admin-airhouse-diagnosis-error").getAttribute("data-failure")).toBe("no-tenant");
    expect(t("admin-airhouse-diagnosis-error").textContent).toContain("no Airhouse tenant");
    expect(t("admin-airhouse-diagnosis-retry")).toBeTruthy();
  });
});

describe("turning on", () => {
  it("asks the minutes, starting empty with 5 as the default, and says where the logs go", async () => {
    answer(diagnosis("off"));
    render(<AirhouseTenantDiagnosis row={row} />);
    await userEvent.click(t("admin-airhouse-diagnosis-on"));
    const input = t("admin-airhouse-diagnosis-minutes") as HTMLInputElement;
    expect(input.value).toBe("");
    expect(input.placeholder).toBe("5");
    expect(t("admin-airhouse-diagnosis-dialog-where").textContent).toContain(
      "airhouse::diagnostics"
    );
    expect(t("admin-airhouse-diagnosis-minutes-help").textContent).toBe(
      "1 to 30 minutes. It turns itself off."
    );
  });

  it("sends the minutes typed, closes, and says so", async () => {
    answer(diagnosis("off"));
    set.mockResolvedValue(ON);
    render(<AirhouseTenantDiagnosis row={row} />);
    await userEvent.click(t("admin-airhouse-diagnosis-on"));
    await userEvent.type(t("admin-airhouse-diagnosis-minutes"), "12");
    await userEvent.click(t("admin-airhouse-diagnosis-start"));
    await waitFor(() => expect(q("admin-airhouse-diagnosis-dialog")).toBeNull());
    expect(set).toHaveBeenCalledExactlyOnceWith({ on: true, minutes: 12 });
    expect(toast.success).toHaveBeenCalledWith("Diagnosis logs on for Pokehouse");
  });

  it("empty means the default of 5", async () => {
    answer(diagnosis("off"));
    set.mockResolvedValue(ON);
    render(<AirhouseTenantDiagnosis row={row} />);
    await userEvent.click(t("admin-airhouse-diagnosis-on"));
    await userEvent.click(t("admin-airhouse-diagnosis-start"));
    await waitFor(() => expect(set).toHaveBeenCalledWith({ on: true, minutes: 5 }));
  });

  it("refuses 0 and 31 in the field, with nothing sent", async () => {
    answer(diagnosis("off"));
    render(<AirhouseTenantDiagnosis row={row} />);
    await userEvent.click(t("admin-airhouse-diagnosis-on"));
    for (const bad of ["0", "31"]) {
      await userEvent.clear(t("admin-airhouse-diagnosis-minutes"));
      await userEvent.type(t("admin-airhouse-diagnosis-minutes"), bad);
      expect(t("admin-airhouse-diagnosis-minutes-error").textContent).toBe("From 1 to 30 minutes.");
      expect((t("admin-airhouse-diagnosis-start") as HTMLButtonElement).disabled).toBe(true);
    }
    expect(set).not.toHaveBeenCalled();
  });

  it("when it is already on, says that this starts the clock again", async () => {
    answer(ON);
    render(<AirhouseTenantDiagnosis row={row} />);
    await userEvent.click(t("admin-airhouse-diagnosis-on"));
    expect(t("admin-airhouse-diagnosis-minutes-help").textContent).toContain(
      "starts the clock again"
    );
  });

  it.each([
    ["unsupported", "This engine version cannot do this."],
    ["idle", "Run a query first"],
    ["forbidden", "AIRHOUSE_MONITORING_TOKEN"],
    ["unreachable", "No pod answered."]
  ] as const)("a %s answer keeps the dialog open and says why", async (state, words) => {
    answer(diagnosis("off"));
    set.mockResolvedValue(diagnosis(state));
    render(<AirhouseTenantDiagnosis row={row} />);
    await userEvent.click(t("admin-airhouse-diagnosis-on"));
    await userEvent.click(t("admin-airhouse-diagnosis-start"));
    await waitFor(() =>
      expect(t("admin-airhouse-diagnosis-start-error").textContent).toContain(words)
    );
    expect(t("admin-airhouse-diagnosis-dialog")).toBeTruthy();
    expect(toast.success).not.toHaveBeenCalled();
  });

  it("a request Oxy refused shows the server's reason in the dialog", async () => {
    answer(diagnosis("off"));
    set.mockRejectedValue(new Error("minutes must be from 1 to 30 (got 99)"));
    render(<AirhouseTenantDiagnosis row={row} />);
    await userEvent.click(t("admin-airhouse-diagnosis-on"));
    await userEvent.click(t("admin-airhouse-diagnosis-start"));
    await waitFor(() =>
      expect(t("admin-airhouse-diagnosis-start-error").textContent).toContain("got 99")
    );
  });

  it("Cancel closes it and sends nothing", async () => {
    answer(diagnosis("off"));
    render(<AirhouseTenantDiagnosis row={row} />);
    await userEvent.click(t("admin-airhouse-diagnosis-on"));
    await userEvent.click(t("admin-airhouse-diagnosis-cancel"));
    await waitFor(() => expect(q("admin-airhouse-diagnosis-dialog")).toBeNull());
    expect(set).not.toHaveBeenCalled();
  });
});

describe("turning off", () => {
  it("sends the off and says so", async () => {
    answer(ON);
    set.mockResolvedValue(diagnosis("off"));
    render(<AirhouseTenantDiagnosis row={row} />);
    await userEvent.click(t("admin-airhouse-diagnosis-off"));
    await waitFor(() =>
      expect(toast.success).toHaveBeenCalledWith("Diagnosis logs off for Pokehouse")
    );
    expect(set).toHaveBeenCalledExactlyOnceWith({ on: false });
  });

  it("a pod that could not be told is an error toast with its sentence", async () => {
    answer(ON);
    set.mockResolvedValue(diagnosis("unreachable"));
    render(<AirhouseTenantDiagnosis row={row} />);
    await userEvent.click(t("admin-airhouse-diagnosis-off"));
    await waitFor(() => expect(toast.error).toHaveBeenCalledWith("No pod answered."));
    expect(toast.success).not.toHaveBeenCalled();
  });

  it("a failed request is an error toast with the server's reason", async () => {
    answer(ON);
    set.mockRejectedValue(new Error("internal error"));
    render(<AirhouseTenantDiagnosis row={row} />);
    await userEvent.click(t("admin-airhouse-diagnosis-off"));
    await waitFor(() => expect(toast.error).toHaveBeenCalledWith("internal error"));
  });

  it("the control is disabled while the request is out", () => {
    answer(ON);
    setting.pending = true;
    render(<AirhouseTenantDiagnosis row={row} />);
    expect((t("admin-airhouse-diagnosis-off") as HTMLButtonElement).disabled).toBe(true);
  });
});
