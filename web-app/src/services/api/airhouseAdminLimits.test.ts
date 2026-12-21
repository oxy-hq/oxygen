// @vitest-environment jsdom

import { beforeEach, describe, expect, it, vi } from "vitest";

const { get, put } = vi.hoisted(() => ({ get: vi.fn(), put: vi.fn() }));
vi.mock("./axios", () => ({ apiClient: { get, put } }));

import { getAirhouseLimits, setAirhouseLimits } from "./airhouseAdmin";

beforeEach(() => {
  get.mockReset();
  put.mockReset();
});

describe("the limits calls", () => {
  it("reads a workspace's limits from its own route", async () => {
    get.mockResolvedValue({ data: { tenant: "oxy-ws-1" } });
    await expect(getAirhouseLimits("w-1")).resolves.toEqual({ tenant: "oxy-ws-1" });
    expect(get).toHaveBeenCalledExactlyOnceWith("/admin/workspaces/w-1/airhouse/limits");
  });

  it("puts all three limits, null for the ones that are cleared", async () => {
    put.mockResolvedValue({ data: { tenant: "oxy-ws-1" } });
    await setAirhouseLimits("w-1", {
      max_concurrent_queries: 2,
      query_timeout_secs: null,
      max_result_rows: null
    });
    expect(put).toHaveBeenCalledExactlyOnceWith("/admin/workspaces/w-1/airhouse/limits", {
      max_concurrent_queries: 2,
      query_timeout_secs: null,
      max_result_rows: null
    });
  });
});
