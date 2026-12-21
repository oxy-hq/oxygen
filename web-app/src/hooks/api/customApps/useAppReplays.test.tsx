// @vitest-environment jsdom
import { focusManager, QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook, waitFor } from "@testing-library/react";
import { AxiosError, type AxiosResponse } from "axios";
import type { ReactNode } from "react";
import { toast } from "sonner";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  AppReplaysService,
  type ReplayRecording,
  type ReplaySummary
} from "@/services/api/appReplays";

vi.mock("@/services/api/appReplays", () => ({
  AppReplaysService: { deleteForUser: vi.fn(), get: vi.fn(), list: vi.fn() }
}));
vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));

import { sessionInsightsKeys as keys } from "./sessionInsightsKeys";
import { useAppReplay, useAppReplays, useDeleteViewerReplays } from "./useAppReplays";

const deleteForUser = vi.mocked(AppReplaysService.deleteForUser);
const get = vi.mocked(AppReplaysService.get);
const list = vi.mocked(AppReplaysService.list);

const wrapperOf =
  (queryClient: QueryClient) =>
  ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
  );
const newClient = () => new QueryClient({ defaultOptions: { queries: { retry: false } } });

const window_ = { hours: 168, environment: "production" };

/** One cached read under each key a session-insights hook uses, for app `ops` and app `other`. */
const reads = {
  list: keys.replayList("acme", "ops", { ...window_, limit: 100 }),
  facets: keys.replayFacets("acme", "ops", window_),
  forms: keys.forms("acme", "ops", window_),
  formFields: keys.formFields("acme", "ops", { ...window_, path: "/", form: "f" }),
  heatmapScreens: keys.heatmapScreens("acme", "ops", { ...window_, device: "desktop" }),
  heatmap: keys.heatmap("acme", "ops", "/", { ...window_, device: "desktop" }),
  notes: keys.insightNotes("acme", "ops", "digest", "", "production"),
  recording: keys.replayRecording("acme", "ops", "rec-1", "production"),
  live: keys.replayLiveViewers("acme", "ops", "production"),
  otherAppFacets: keys.replayFacets("acme", "other", window_)
};

const deletePerson = async () => {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  for (const key of Object.values(reads)) queryClient.setQueryData(key, { cached: true });
  const { result } = renderHook(() => useDeleteViewerReplays("acme", "ops"), {
    wrapper: ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
    )
  });
  await act(async () => {
    await result.current.mutateAsync("user-1");
  });
  return queryClient;
};

afterEach(() => {
  vi.useRealTimers();
  focusManager.setFocused(undefined);
  vi.clearAllMocks();
});

describe("useDeleteViewerReplays", () => {
  it("re-reads everything built from the app's recordings, so the person leaves each of them", async () => {
    deleteForUser.mockResolvedValue({ deletedChunks: 3 });
    const queryClient = await deletePerson();

    const stale = (key: readonly unknown[]) => queryClient.getQueryState(key)?.isInvalidated;
    expect(stale(reads.list)).toBe(true);
    expect(stale(reads.facets)).toBe(true);
    expect(stale(reads.forms)).toBe(true);
    expect(stale(reads.formFields)).toBe(true);
    expect(stale(reads.heatmapScreens)).toBe(true);
    expect(stale(reads.heatmap)).toBe(true);
    expect(stale(reads.notes)).toBe(true);
  });

  it("drops the recordings themselves and leaves other apps and the live view alone", async () => {
    deleteForUser.mockResolvedValue({ deletedChunks: 3 });
    const queryClient = await deletePerson();

    expect(queryClient.getQueryState(reads.recording)).toBeUndefined();
    expect(queryClient.getQueryState(reads.otherAppFacets)?.isInvalidated).toBe(false);
    expect(queryClient.getQueryState(reads.live)?.isInvalidated).toBe(false);
  });

  it("says what is still finishing when the server deleted the recordings but not yet their index", async () => {
    const note =
      "recordings deleted; their index is still being cleared, and that finishes in the background within ten minutes";
    deleteForUser.mockResolvedValue({ deletedChunks: 3, pending: true, note });
    const queryClient = await deletePerson();

    expect(toast.success).toHaveBeenCalledWith("Deleted 3 recording chunks.", {
      description: note
    });
    expect(queryClient.getQueryState(reads.list)?.isInvalidated).toBe(true);
  });

  it("thanks plainly for a delete that finished", async () => {
    deleteForUser.mockResolvedValue({ deletedChunks: 1 });
    await deletePerson();
    expect(toast.success).toHaveBeenCalledWith("Deleted 1 recording chunk.");
  });

  it("shows the server's own words when a delete fails", async () => {
    const error = "recordings deleted, index not cleared; delete again";
    deleteForUser.mockRejectedValue(
      new AxiosError(
        "Request failed with status code 502",
        "ERR_BAD_RESPONSE",
        undefined,
        undefined,
        {
          status: 502,
          data: { error }
        } as AxiosResponse
      )
    );
    const { result } = renderHook(() => useDeleteViewerReplays("acme", "ops"), {
      wrapper: wrapperOf(newClient())
    });
    await act(async () => {
      await result.current.mutateAsync("user-1").catch(() => {});
    });
    expect(toast.error).toHaveBeenCalledWith(error);
  });
});

describe("useAppReplay", () => {
  it("does not read a recording again when the console's tab gets focus back", async () => {
    // Only the clock is faked: React Query's own timers run as usual.
    vi.useFakeTimers({ toFake: ["Date"] });
    get.mockResolvedValue({ events: [] } as unknown as ReplayRecording);
    renderHook(() => useAppReplay("acme", "ops", "rec-1", "production"), {
      wrapper: wrapperOf(newClient())
    });
    await waitFor(() => expect(get).toHaveBeenCalledTimes(1));

    // Past the minute a read stays fresh, the tab loses focus and gets it back.
    vi.setSystemTime(Date.now() + 61_000);
    act(() => {
      focusManager.setFocused(false);
      focusManager.setFocused(true);
    });
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(get).toHaveBeenCalledTimes(1);
  });
});

describe("useAppReplays", () => {
  const row = (recordingId: string) => ({ recordingId }) as ReplaySummary;
  const read = (props: { problems: boolean; hours: number }) =>
    useAppReplays("acme", "ops", { ...props, environment: "production" });

  it("asks the server for sessions with problems, before it caps the list", async () => {
    list.mockResolvedValue({ replays: [row("rough")] });
    renderHook(() => read({ problems: true, hours: 168 }), { wrapper: wrapperOf(newClient()) });
    await waitFor(() =>
      expect(list).toHaveBeenCalledWith(
        "acme",
        "ops",
        expect.objectContaining({ hours: 168, limit: 100, problems: true })
      )
    );
  });

  it("keeps the list on screen while the problems-only read is on its way, and only then", async () => {
    list
      .mockResolvedValueOnce({ replays: [row("calm"), row("rough")] })
      .mockReturnValue(new Promise(() => {}));
    const { result, rerender } = renderHook(read, {
      initialProps: { problems: false, hours: 168 },
      wrapper: wrapperOf(newClient())
    });
    await waitFor(() => expect(result.current.data?.replays).toHaveLength(2));

    rerender({ problems: true, hours: 168 });
    expect(result.current.isPlaceholderData).toBe(true);
    expect(result.current.data?.replays).toHaveLength(2);

    // Another window is another list: nothing stands in for it.
    rerender({ problems: true, hours: 720 });
    expect(result.current.data).toBeUndefined();
  });
});
