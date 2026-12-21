// @vitest-environment jsdom

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import queryKeys from "@/hooks/api/queryKey";
import type { TenantLimits } from "@/pages/admin/AdminAirhouse/limitsModel";

const { getLimits, setLimits } = vi.hoisted(() => ({ getLimits: vi.fn(), setLimits: vi.fn() }));
vi.mock("@/services/api/airhouseAdmin", () => ({
  getAirhouseLimits: getLimits,
  setAirhouseLimits: setLimits
}));

import { useAirhouseLimits, useSetAirhouseLimits } from "./useAdminAirhouse";

const limits = (c: number | null): TenantLimits => ({
  tenant: "oxy-ws-1",
  overrides: { max_concurrent_queries: c, query_timeout_secs: null, max_result_rows: null },
  default: { max_concurrent_queries: 16, query_timeout_secs: 300, max_result_rows: null },
  ceiling: { max_concurrent_queries: 256, query_timeout_secs: 300, max_result_rows: null },
  effective: { max_concurrent_queries: c ?? 16, query_timeout_secs: 300, max_result_rows: null },
  updated_at: null
});

// The client the test under way renders with, set by `wrapper` so the wrapper component itself
// is defined once, at module level.
let current: QueryClient;
const Wrapper = ({ children }: { children: ReactNode }) => (
  <QueryClientProvider client={current}>{children}</QueryClientProvider>
);
const wrapper = (qc: QueryClient) => {
  current = qc;
  return Wrapper;
};

beforeEach(() => {
  getLimits.mockReset();
  setLimits.mockReset();
});

describe("useAirhouseLimits", () => {
  it("does not retry a refusal: an Airhouse with no limits route answers the same every time", async () => {
    getLimits.mockRejectedValue(new Error("no route"));
    // The app's default is to retry; this hook must not inherit it.
    const qc = new QueryClient({ defaultOptions: { queries: { retry: 3, retryDelay: 1 } } });
    const { result } = renderHook(() => useAirhouseLimits("w-1"), { wrapper: wrapper(qc) });
    await waitFor(() => expect(result.current.isError).toBe(true));
    expect(getLimits).toHaveBeenCalledTimes(1);
  });

  it("is keyed by workspace, so two panels do not share an answer", async () => {
    getLimits.mockResolvedValue(limits(null));
    const qc = new QueryClient();
    renderHook(() => useAirhouseLimits("w-1"), { wrapper: wrapper(qc) });
    renderHook(() => useAirhouseLimits("w-2"), { wrapper: wrapper(qc) });
    await waitFor(() => expect(getLimits).toHaveBeenCalledTimes(2));
    expect(getLimits).toHaveBeenCalledWith("w-1");
    expect(getLimits).toHaveBeenCalledWith("w-2");
  });

  it("reads nothing while disabled", () => {
    const qc = new QueryClient();
    renderHook(() => useAirhouseLimits("w-1", { enabled: false }), { wrapper: wrapper(qc) });
    expect(getLimits).not.toHaveBeenCalled();
  });
});

describe("useSetAirhouseLimits", () => {
  it("shows the engine's answer in the panel's cache at once, and reads it again", async () => {
    const qc = new QueryClient();
    qc.setQueryData(queryKeys.airhouse.adminLimits("w-1"), limits(null));
    getLimits.mockResolvedValue(limits(2));
    setLimits.mockResolvedValue(limits(2));
    const { result } = renderHook(() => useSetAirhouseLimits("w-1"), { wrapper: wrapper(qc) });
    const body = { max_concurrent_queries: 2, query_timeout_secs: null, max_result_rows: null };
    await act(async () => {
      await result.current.mutateAsync(body);
    });
    expect(setLimits).toHaveBeenCalledExactlyOnceWith("w-1", body);
    expect(
      qc.getQueryData<TenantLimits>(queryKeys.airhouse.adminLimits("w-1"))?.overrides
        .max_concurrent_queries
    ).toBe(2);
    expect(qc.getQueryState(queryKeys.airhouse.adminLimits("w-1"))?.isInvalidated).toBe(true);
  });

  it("leaves the cache alone when the save is refused", async () => {
    const qc = new QueryClient();
    qc.setQueryData(queryKeys.airhouse.adminLimits("w-1"), limits(null));
    setLimits.mockRejectedValue(new Error("refused"));
    const { result } = renderHook(() => useSetAirhouseLimits("w-1"), { wrapper: wrapper(qc) });
    await act(async () => {
      await result.current
        .mutateAsync({ max_concurrent_queries: 2, query_timeout_secs: null, max_result_rows: null })
        .catch(() => undefined);
    });
    expect(
      qc.getQueryData<TenantLimits>(queryKeys.airhouse.adminLimits("w-1"))?.overrides
        .max_concurrent_queries
    ).toBeNull();
  });
});
