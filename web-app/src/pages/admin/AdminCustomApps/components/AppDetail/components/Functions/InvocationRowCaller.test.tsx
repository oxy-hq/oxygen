// @vitest-environment jsdom

import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { FunctionInvocation } from "@/types/apps";
import { InvocationRow } from "./InvocationRow";

vi.mock("@/hooks/api/customApps/useAppFunctions", () => ({
  useInvocationCalls: () => ({ data: undefined })
}));
vi.mock("../CallWaterfall/InvocationCalls", () => ({ InvocationCalls: () => null }));

const iv = (over: Partial<FunctionInvocation> = {}): FunctionInvocation => ({
  id: "i1",
  mode: "route",
  status: "success",
  failed: false,
  result_status: null,
  duration_ms: 12,
  error: null,
  created_at: "2026-12-20T02:00:00Z",
  has_result: true,
  function_name: "sync",
  ...over
});

const row = (over: Partial<FunctionInvocation>) =>
  render(
    <ul>
      <InvocationRow appId='app-1' iv={iv(over)} showFunction />
    </ul>
  );

afterEach(cleanup);

describe("an invocation row's caller and error kind", () => {
  it("shows a person's email with its kind", () => {
    row({ caller: { kind: "user", label: "ana@oxy.tech" } });
    const caller = screen.getByTestId("admin-app-invocation-caller");
    expect(caller.textContent).toBe("user · ana@oxy.tech");
    expect(caller.getAttribute("data-caller-kind")).toBe("user");
  });

  it("shows a credential by name, and a schedule or webhook as system", () => {
    row({ caller: { kind: "token", label: "ci" } });
    expect(screen.getByTestId("admin-app-invocation-caller").textContent).toBe("token · ci");
    cleanup();
    row({ mode: "schedule", caller: { kind: "system", label: null } });
    expect(screen.getByTestId("admin-app-invocation-caller").textContent).toBe("system");
  });

  it("draws a dash for a row that records no caller, and nothing for an older server", () => {
    row({ caller: null });
    expect(screen.getByTestId("admin-app-invocation-caller").textContent).toBe("—");
    cleanup();
    row({});
    expect(screen.queryByTestId("admin-app-invocation-caller")).toBeNull();
  });

  it("names the error kind on a failed row only", () => {
    row({ status: "error", failed: true, error: "boom", error_kind: "host_call" });
    expect(screen.getByTestId("admin-app-invocation-error-kind").textContent).toBe("host_call");
    cleanup();
    row({ error_kind: "host_call" });
    expect(screen.queryByTestId("admin-app-invocation-error-kind")).toBeNull();
  });
});
