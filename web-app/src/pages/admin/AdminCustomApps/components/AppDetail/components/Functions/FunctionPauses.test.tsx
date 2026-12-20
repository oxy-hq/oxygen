// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { AppFunctionSummary } from "@/types/apps";
import { Functions } from ".";

let fns: AppFunctionSummary[] = [];

vi.mock("@/hooks/api/customApps/useAppFunctions", () => ({
  useAppFunctions: () => ({ isPending: false, isError: false, data: fns })
}));
vi.mock("@/hooks/api/customApps/useFunctionPauses", () => ({
  useSetFunctionAccess: () => ({ mutate: vi.fn(), isPending: false, error: null, reset: vi.fn() })
}));
vi.mock("./FunctionDetail", () => ({ FunctionDetail: () => null }));

const fn = (over: Partial<AppFunctionSummary>): AppFunctionSummary => ({
  name: "sync",
  route: true,
  schedule: null,
  timezone: null,
  airway: false,
  timeout_seconds: null,
  retries: null,
  secrets_write: false,
  destinations: [],
  ...over
});

afterEach(cleanup);

const list = () => render(<Functions appId='app-1' selected={null} onSelect={() => undefined} />);

describe("the function list and its pauses", () => {
  it("marks a paused function and offers to resume it", () => {
    fns = [
      fn({
        pause: {
          scope: "all",
          reason: "loops",
          by: "ana@oxy.tech",
          at: "2026-12-20T02:00:00Z",
          until: null
        }
      })
    ];
    list();
    expect(screen.getByTestId("admin-app-function-sync-paused").textContent).toContain("paused");
    expect(screen.getByTestId("admin-app-function-sync-pause").textContent).toBe("Resume…");
  });

  it("says a schedule-only pause is the schedule that is held", () => {
    fns = [
      fn({
        schedule: "0 * * * *",
        pause: {
          scope: "schedule",
          reason: "r",
          by: "a@b.c",
          at: "2026-12-20T02:00:00Z",
          until: "2026-12-21T02:00:00Z"
        }
      })
    ];
    list();
    expect(screen.getByTestId("admin-app-function-sync-paused").textContent).toContain(
      "schedule paused"
    );
  });

  it("shows no mark on a function nothing holds, and offers to pause it", () => {
    fns = [fn({}), fn({ name: "other", pause: null })];
    list();
    expect(screen.queryByTestId("admin-app-function-sync-paused")).toBeNull();
    expect(screen.queryByTestId("admin-app-function-other-paused")).toBeNull();
    expect(screen.getByTestId("admin-app-function-sync-pause").textContent).toBe("Pause…");
  });

  // The toggle and the pause control are siblings: a button inside a button is invalid, and
  // pressing Pause must not open the function's detail.
  it("keeps the pause control outside the row's toggle", () => {
    fns = [fn({})];
    list();
    const toggle = screen.getByRole("button", { expanded: false });
    expect(toggle.contains(screen.getByTestId("admin-app-function-sync-pause"))).toBe(false);
  });
});
