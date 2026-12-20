// @vitest-environment jsdom

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { apiClient } from "@/services/api/axios";
import { useSetAppAccess } from "./useAppAccess";
import { useOrgRoleMap } from "./useOrgRoleMap";

vi.mock("@/services/api/axios", () => ({
  apiClient: { get: vi.fn(), put: vi.fn() }
}));

const get = vi.mocked(apiClient.get);
const put = vi.mocked(apiClient.put);

const wrapper = () => {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={client}>{children}</QueryClientProvider>
  );
};

const mapReads = () => get.mock.calls.filter(([url]) => url === "/orgs/o1/role-map").length;

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("useOrgRoleMap", () => {
  it("reads the org's own route", async () => {
    get.mockResolvedValue({ data: { people_total: 3 } });
    const { result } = renderHook(() => useOrgRoleMap("o1", true), { wrapper: wrapper() });
    await waitFor(() => expect(result.current.data).toEqual({ people_total: 3 }));
    expect(mapReads()).toBe(1);
  });

  it("asks nothing for a viewer who may not see it", () => {
    const { result } = renderHook(() => useOrgRoleMap("o1", false), { wrapper: wrapper() });
    expect(result.current.fetchStatus).toBe("idle");
    expect(get).not.toHaveBeenCalled();
  });

  it("reads again after an app's access is saved", async () => {
    get.mockResolvedValue({ data: { people_total: 3 } });
    put.mockResolvedValue({ data: { visibility: "members", grants: [] } });
    const { result } = renderHook(
      () => ({
        map: useOrgRoleMap("o1", true),
        save: useSetAppAccess({ kind: "org", orgId: "o1" })
      }),
      { wrapper: wrapper() }
    );
    await waitFor(() => expect(result.current.map.isSuccess).toBe(true));
    expect(mapReads()).toBe(1);
    act(() => {
      result.current.save.mutate({ appId: "a2", body: { visibility: "members", grants: [] } });
    });
    await waitFor(() => expect(mapReads()).toBe(2));
  });
});
