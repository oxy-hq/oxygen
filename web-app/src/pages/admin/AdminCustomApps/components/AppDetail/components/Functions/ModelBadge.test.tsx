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

const fn = (name: string, llm?: boolean): AppFunctionSummary => ({
  name,
  route: true,
  schedule: null,
  timezone: null,
  airway: false,
  timeout_seconds: null,
  retries: null,
  secrets_write: false,
  destinations: [],
  llm
});

afterEach(cleanup);

describe("Functions list model badge", () => {
  it("shows the Model badge only on a function that may call the model", () => {
    fns = [fn("read-bill", true), fn("plain", false), fn("older")];
    render(<Functions appId='app-1' selected={null} onSelect={() => {}} />);
    expect(screen.getByTestId("admin-app-function-read-bill-model").textContent).toBe("Model");
    expect(screen.queryByTestId("admin-app-function-plain-model")).toBeNull();
    expect(screen.queryByTestId("admin-app-function-older-model")).toBeNull();
  });
});
