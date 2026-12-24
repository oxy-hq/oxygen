// @vitest-environment jsdom

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import queryKeys from "@/hooks/api/queryKey";

const { get, set, run } = vi.hoisted(() => ({ get: vi.fn(), set: vi.fn(), run: vi.fn() }));
vi.mock("@/services/api/airhouseAdmin", () => ({
  getAirhouseMaintenance: get,
  setAirhouseMaintenance: set,
  runAirhouseMaintenance: run
}));

import { useAirhouseMaintenance, useChangeAirhouseMaintenance } from "./useAdminAirhouse";

const key = queryKeys.airhouse.adminMaintenance("w-1");

let current: QueryClient;
const Wrapper = ({ children }: { children: ReactNode }) => (
  <QueryClientProvider client={current}>{children}</QueryClientProvider>
);
const wrapper = (qc: QueryClient) => {
  current = qc;
  return Wrapper;
};

beforeEach(() => {
  get.mockReset();
  set.mockReset();
  run.mockReset();
});

describe("useAirhouseMaintenance", () => {
  it("does not retry: a build with no such route answers the same every time", async () => {
    get.mockRejectedValue(new Error("no route"));
    const qc = new QueryClient({ defaultOptions: { queries: { retry: 3, retryDelay: 1 } } });
    const { result } = renderHook(() => useAirhouseMaintenance("w-1"), { wrapper: wrapper(qc) });
    await waitFor(() => expect(result.current.isError).toBe(true));
    expect(get).toHaveBeenCalledTimes(1);
  });
});

describe("useChangeAirhouseMaintenance", () => {
  const change = async (what: Parameters<typeof set>[1]) => {
    const qc = new QueryClient();
    qc.setQueryData(key, { paused: false });
    const { result } = renderHook(() => useChangeAirhouseMaintenance("w-1"), {
      wrapper: wrapper(qc)
    });
    await act(async () => {
      await result.current.mutateAsync(what).catch(() => undefined);
    });
    return qc;
  };

  it("sends a pause to the PUT and shows the answer", async () => {
    set.mockResolvedValue({ paused: true });
    const body = { paused: true as const, reason: "r" };
    const qc = await change(body);
    expect(set).toHaveBeenCalledExactlyOnceWith("w-1", body);
    expect(run).not.toHaveBeenCalled();
    expect(qc.getQueryData(key)).toEqual({ paused: true });
  });

  it("reads the state again after a refused run", async () => {
    run.mockRejectedValue(new Error("Paused, resume first."));
    const qc = await change("run");
    expect(run).toHaveBeenCalledExactlyOnceWith("w-1");
    expect(set).not.toHaveBeenCalled();
    expect(qc.getQueryState(key)?.isInvalidated).toBe(true);
  });
});
