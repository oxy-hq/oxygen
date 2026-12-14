// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AppReplaysService } from "@/services/api/appReplays";

vi.mock("@/services/api/appReplays", () => ({
  AppReplaysService: { deleteForUser: vi.fn() }
}));
vi.mock("sonner", () => ({ toast: { success: vi.fn(), error: vi.fn() } }));

import { sessionInsightsKeys as keys } from "./sessionInsightsKeys";
import { useDeleteViewerReplays } from "./useAppReplays";

const deleteForUser = vi.mocked(AppReplaysService.deleteForUser);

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
});
