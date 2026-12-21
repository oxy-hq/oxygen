// @vitest-environment jsdom

import { beforeEach, describe, expect, it, vi } from "vitest";

const { get, post, del } = vi.hoisted(() => ({ get: vi.fn(), post: vi.fn(), del: vi.fn() }));
vi.mock("./axios", () => ({ apiClient: { get, post, delete: del } }));

import {
  getAirhouseDiagnosis,
  startAirhouseDiagnosis,
  stopAirhouseDiagnosis
} from "./airhouseAdmin";

beforeEach(() => {
  get.mockReset();
  post.mockReset();
  del.mockReset();
});

describe("the diagnosis calls", () => {
  it("reads a workspace's switch from its own route", async () => {
    get.mockResolvedValue({ data: { state: "off" } });
    await expect(getAirhouseDiagnosis("w-1")).resolves.toEqual({ state: "off" });
    expect(get).toHaveBeenCalledExactlyOnceWith("/admin/workspaces/w-1/airhouse/diagnostics");
  });

  it("turns it on with the minutes, or with an empty body for the engine's default", async () => {
    post.mockResolvedValue({ data: { state: "on" } });
    await startAirhouseDiagnosis("w-1", 12);
    await startAirhouseDiagnosis("w-1");
    expect(post).toHaveBeenNthCalledWith(1, "/admin/workspaces/w-1/airhouse/diagnostics", {
      minutes: 12
    });
    expect(post).toHaveBeenNthCalledWith(2, "/admin/workspaces/w-1/airhouse/diagnostics", {});
  });

  it("turns it off with a DELETE", async () => {
    del.mockResolvedValue({ data: { state: "off" } });
    await stopAirhouseDiagnosis("w-1");
    expect(del).toHaveBeenCalledExactlyOnceWith("/admin/workspaces/w-1/airhouse/diagnostics");
  });
});
