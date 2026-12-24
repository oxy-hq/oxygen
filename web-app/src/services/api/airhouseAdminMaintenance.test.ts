// @vitest-environment jsdom

import { beforeEach, describe, expect, it, vi } from "vitest";

const { get, put, post } = vi.hoisted(() => ({ get: vi.fn(), put: vi.fn(), post: vi.fn() }));
vi.mock("./axios", () => ({ apiClient: { get, put, post } }));

import {
  getAirhouseMaintenance,
  runAirhouseMaintenance,
  setAirhouseMaintenance
} from "./airhouseAdmin";

const base = "/admin/workspaces/w-1/airhouse/maintenance";

beforeEach(() => {
  for (const call of [get, put, post]) {
    call.mockReset();
    call.mockResolvedValue({ data: { tenant: "oxy-ws-1" } });
  }
});

describe("the maintenance calls", () => {
  it("reads, changes and asks to run on the workspace's own routes", async () => {
    await getAirhouseMaintenance("w-1");
    await setAirhouseMaintenance("w-1", { paused: false });
    await runAirhouseMaintenance("w-1");
    expect(get).toHaveBeenCalledExactlyOnceWith(base);
    expect(put).toHaveBeenCalledExactlyOnceWith(base, { paused: false });
    expect(post).toHaveBeenCalledExactlyOnceWith(`${base}/run`);
  });
});
