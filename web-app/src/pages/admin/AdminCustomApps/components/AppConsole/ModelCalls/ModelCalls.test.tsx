// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AppLlmUsage, CustomApp } from "@/types/apps";
import { ModelCallsPanel } from ".";

const mutate = vi.fn();
let fns: { llm?: boolean }[] = [];
let fnsFailed = false;
let usagePending = false;
let usage: AppLlmUsage;
let mutationError: Error | null = null;

vi.mock("@/hooks/api/customApps/useAppLlmUsage", () => ({
  useAppLlmUsage: () => ({
    isPending: usagePending,
    isError: false,
    data: usagePending ? undefined : usage
  }),
  useSetAppLlmAccess: () => ({ mutate, isPending: false, error: mutationError })
}));

vi.mock("@/hooks/api/customApps/useAppFunctions", () => ({
  useAppFunctions: () => ({
    isPending: false,
    isError: fnsFailed,
    data: fnsFailed ? undefined : fns
  })
}));

const APP = { id: "app-1" } as CustomApp;

const FIXTURE: AppLlmUsage = {
  days: 30,
  paused: false,
  total: {
    calls: 128,
    failed_calls: 3,
    input_tokens: 1_000_000,
    output_tokens: 200_000,
    cache_read_tokens: 0,
    cache_write_tokens: 0,
    cost_usd: 12.3456
  },
  by_function: [
    {
      function_name: "read-bill",
      environment: "production",
      calls: 120,
      failed_calls: 3,
      input_tokens: 900_000,
      output_tokens: 150_000,
      cost_usd: 10,
      last_called_at: "2026-12-11T09:00:00Z"
    }
  ],
  by_model: [
    { model: "claude-sonnet-5-5", calls: 120, input_tokens: 1, output_tokens: 1, cost_usd: 1 },
    { model: "claude-haiku-5-5", calls: 8, input_tokens: 1, output_tokens: 1, cost_usd: 1 }
  ],
  by_day: [{ day: "2026-12-11", calls: 128, input_tokens: 1, output_tokens: 1, cost_usd: 1 }]
};

const text = (id: string) => screen.getByTestId(id).textContent;

beforeEach(() => {
  usage = FIXTURE;
  fns = [];
  fnsFailed = false;
  usagePending = false;
  mutationError = null;
});
afterEach(() => {
  cleanup();
  mutate.mockReset();
});

describe("ModelCallsPanel", () => {
  const quiet = (over: Partial<AppLlmUsage> = {}): AppLlmUsage => ({
    ...FIXTURE,
    total: { ...FIXTURE.total, calls: 0, failed_calls: 0, input_tokens: 0, output_tokens: 0 },
    by_function: [],
    by_model: [],
    by_day: [],
    ...over
  });

  it("is absent when no function declares llm, nothing was called and it is not paused", () => {
    usage = quiet();
    fns = [{ llm: false }, {}];
    render(<ModelCallsPanel app={APP} />);
    expect(screen.queryByTestId("apps-console-panel-model-calls")).toBeNull();
    expect(screen.queryByTestId("model-calls-change")).toBeNull();
  });

  it("shows when the functions list failed, since nothing says no function declares llm", () => {
    fnsFailed = true;
    usage = quiet();
    render(<ModelCallsPanel app={APP} />);
    expect(screen.getByTestId("model-calls-change").textContent).toBe("Pause…");
    expect(screen.getByTestId("model-calls-empty")).toBeTruthy();
  });

  it("is absent while usage loads and no function declares llm", () => {
    usagePending = true;
    render(<ModelCallsPanel app={APP} />);
    expect(screen.queryByTestId("apps-console-panel-model-calls")).toBeNull();
  });

  it("shows the empty line and Pause… when a function declares llm but nothing was called", () => {
    usage = quiet();
    fns = [{ llm: true }];
    render(<ModelCallsPanel app={APP} />);
    expect(text("model-calls-empty")).toBe("No model calls in the last 30 days.");
    expect(text("model-calls-change")).toBe("Pause…");
    expect(screen.queryByTestId("model-calls-table")).toBeNull();
  });

  it("shows when paused with no calls and nothing declares llm", () => {
    usage = quiet({ paused: true });
    render(<ModelCallsPanel app={APP} />);
    expect(text("model-calls-state")).toBe("Paused");
    expect(text("model-calls-change")).toBe("Resume…");
  });

  it("renders the totals, one row per function and environment, and the models used", () => {
    render(<ModelCallsPanel app={APP} />);
    expect(text("model-calls-total-calls")).toBe("128");
    expect(text("model-calls-total-failed")).toBe("3");
    expect(text("model-calls-total-tokens")).toBe("1.2M");
    expect(text("model-calls-total-cost")).toBe("est. $12.35");
    expect(screen.getByTestId("apps-console-model-calls").textContent).toContain(
      "128 calls · 3 failed · 1.2M tokens · est. $12.35"
    );
    const heads = Array.from(screen.getAllByRole("columnheader")).map((h) => h.textContent);
    expect(heads).toEqual(["Function", "Environment", "Calls", "Failed", "Est. cost", "Last call"]);
    const row = screen.getByTestId("model-calls-row-read-bill-production");
    expect(row.textContent).toContain("read-bill");
    expect(row.textContent).toContain("production");
    expect(row.textContent).toContain("120");
    expect(row.textContent).toContain("$10.00");
    expect(text("model-calls-models")).toBe("claude-sonnet-5-5 (120), claude-haiku-5-5 (8)");
    expect(text("model-calls-state")).toBe("Allowed");
  });

  it("shows $0 for a row that spent nothing, not four decimals of zero", () => {
    usage = {
      ...FIXTURE,
      by_function: [{ ...FIXTURE.by_function[0], cost_usd: 0 }]
    };
    render(<ModelCallsPanel app={APP} />);
    const row = screen.getByText("read-bill").closest("tr");
    expect(row?.textContent).toContain("$0");
    expect(row?.textContent).not.toContain("$0.0");
  });

  it("says cost unknown for a cost the server could not price", () => {
    usage = {
      ...FIXTURE,
      total: { ...FIXTURE.total, cost_usd: null },
      by_function: [{ ...FIXTURE.by_function[0], cost_usd: null }]
    };
    render(<ModelCallsPanel app={APP} />);
    expect(text("model-calls-total-cost")).toBe("cost unknown");
    expect(screen.getByTestId("model-calls-row-read-bill-production").textContent).toContain(
      "cost unknown"
    );
  });

  it("shows Allowed read-only, and one click on Pause… sends nothing", () => {
    render(<ModelCallsPanel app={APP} />);
    expect(text("model-calls-state")).toBe("Allowed");
    expect(text("model-calls-change")).toBe("Pause…");
    expect(screen.queryByRole("switch")).toBeNull();
    fireEvent.click(screen.getByTestId("model-calls-change"));
    expect(mutate).not.toHaveBeenCalled();
  });

  it("asks before pausing, naming the effect, then sends paused true", async () => {
    render(<ModelCallsPanel app={APP} />);
    fireEvent.click(screen.getByTestId("model-calls-change"));
    expect(mutate).not.toHaveBeenCalled();
    expect(await screen.findByText(/fail with LlmPaused/)).toBeTruthy();
    fireEvent.click(screen.getByTestId("model-calls-pause-confirm-ok"));
    await waitFor(() => expect(mutate).toHaveBeenCalledTimes(1));
    expect(mutate.mock.calls[0][0]).toBe(true);
  });

  it("sends nothing when the pause confirm is cancelled", async () => {
    render(<ModelCallsPanel app={APP} />);
    fireEvent.click(screen.getByTestId("model-calls-change"));
    fireEvent.click(await screen.findByTestId("model-calls-pause-confirm-cancel"));
    expect(mutate).not.toHaveBeenCalled();
  });

  it("shows Paused read-only, and one click on Resume… sends nothing", () => {
    usage = { ...FIXTURE, paused: true };
    render(<ModelCallsPanel app={APP} />);
    expect(text("model-calls-state")).toBe("Paused");
    expect(text("model-calls-change")).toBe("Resume…");
    fireEvent.click(screen.getByTestId("model-calls-change"));
    expect(mutate).not.toHaveBeenCalled();
  });

  it("asks before resuming, naming the effect, then sends paused false", async () => {
    usage = { ...FIXTURE, paused: true };
    render(<ModelCallsPanel app={APP} />);
    fireEvent.click(screen.getByTestId("model-calls-change"));
    expect(await screen.findByText(/spend the org's key/)).toBeTruthy();
    expect(mutate).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId("model-calls-resume-confirm-ok"));
    await waitFor(() => expect(mutate).toHaveBeenCalledTimes(1));
    expect(mutate.mock.calls[0][0]).toBe(false);
  });

  it("sends nothing when the resume confirm is cancelled", async () => {
    usage = { ...FIXTURE, paused: true };
    render(<ModelCallsPanel app={APP} />);
    fireEvent.click(screen.getByTestId("model-calls-change"));
    fireEvent.click(await screen.findByTestId("model-calls-resume-confirm-cancel"));
    expect(mutate).not.toHaveBeenCalled();
  });

  it("leaves the state where it was and shows the error when the change fails", () => {
    mutationError = new Error("sandbox tokens cannot change this");
    render(<ModelCallsPanel app={APP} />);
    expect(text("model-calls-state")).toBe("Allowed");
    expect(text("model-calls-error")).toContain("sandbox tokens cannot change this");
  });
});
