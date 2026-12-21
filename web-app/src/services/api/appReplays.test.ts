import { beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => ({ get: vi.fn(), delete: vi.fn() }));
vi.mock("./axios", () => ({ apiClient: { get: mocks.get, delete: mocks.delete } }));

import { AppReplaysService } from "./appReplays";

beforeEach(() => {
  mocks.get.mockReset().mockResolvedValue({ data: { replays: [] } });
  mocks.delete.mockReset();
});

const paramsOfList = async (problems?: boolean) => {
  await AppReplaysService.list("acme", "ops", {
    hours: 168,
    limit: 100,
    environment: "production",
    problems
  });
  return mocks.get.mock.calls[0][1].params as Record<string, unknown>;
};

describe("AppReplaysService.list", () => {
  it("asks for sessions with problems as problems=1", async () => {
    expect(await paramsOfList(true)).toEqual({ hours: 168, limit: 100, problems: 1 });
  });

  it("leaves problems out when the whole list is asked for", async () => {
    expect(await paramsOfList(false)).toEqual({ hours: 168, limit: 100 });
    mocks.get.mockClear();
    expect(await paramsOfList()).toEqual({ hours: 168, limit: 100 });
  });
});

describe("AppReplaysService.deleteForUser", () => {
  it("hands back a delete still clearing its index as the server said it", async () => {
    const body = { deletedChunks: 4, pending: true, note: "index still clearing" };
    mocks.delete.mockResolvedValue({ status: 202, data: body });
    expect(await AppReplaysService.deleteForUser("acme", "ops", "u-1")).toEqual(body);
    expect(mocks.delete).toHaveBeenCalledWith("/customer-apps/acme/ops/replays", {
      params: { user_id: "u-1" }
    });
  });
});
