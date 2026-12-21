// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { AxiosError, type AxiosResponse } from "axios";
import { afterEach, describe, expect, it, vi } from "vitest";
import { sessionInsightsKeys } from "@/hooks/api/customApps/sessionInsightsKeys";
import { AppInsightsAiService, type InsightNote } from "@/services/api/appInsightsAi";
import { AppReplaysService, type ReplaySummary } from "@/services/api/appReplays";
import type { CustomApp } from "@/types/apps";

vi.mock("@/services/api/appInsightsAi", () => ({
  AppInsightsAiService: { ask: vi.fn(), notes: vi.fn() }
}));
vi.mock("@/services/api/appReplays", () => ({
  AppReplaysService: { get: vi.fn() }
}));

import { recording, summary } from "./__tests__/fakeRrweb";
import { SessionAiSummary } from "./SessionAiSummary";

const app = { id: "app-1", name: "Ops", org_slug: "acme", slug: "ops" } as CustomApp;

const note = (body: Record<string, unknown>): InsightNote => ({
  kind: "session",
  key: "rec-1",
  createdAt: "2026-11-30T11:00:00Z",
  model: "gpt-4.1",
  status: "done",
  body: { summary: "Filled the checklist.", notes: [], ...body }
});

const badGateway = () =>
  new AxiosError("Request failed with status code 502", "ERR_BAD_RESPONSE", undefined, undefined, {
    status: 502,
    data: { error: "insights query failed" }
  } as AxiosResponse);

/**
 * The summary beside a player: the recording is already read (the player's own read),
 * so the summary reads its extent from that and never reads the recording again.
 */
const renderSummary = (replay: ReplaySummary) => {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  client.setQueryData(
    sessionInsightsKeys.replayRecording("acme", "ops", "rec-1", "production"),
    recording(replay)
  );
  render(
    <QueryClientProvider client={client}>
      <SessionAiSummary app={app} environment='production' recordingId='rec-1' onSeek={vi.fn()} />
    </QueryClientProvider>
  );
};

/** Four minutes twelve, three chunks, long ended (`summary()`). */
const ended = summary();
const minutesAgo = (n: number) => new Date(Date.now() - n * 60_000).toISOString();

afterEach(() => {
  cleanup();
  vi.resetAllMocks();
});

describe("SessionAiSummary", () => {
  it("says the summary could not be read, with a retry, instead of offering a first one", async () => {
    vi.mocked(AppInsightsAiService.notes).mockRejectedValueOnce(badGateway());
    renderSummary(ended);
    // Settled: either the failure is said, or (before the fix) the panel reads as empty.
    await waitFor(() =>
      expect(
        screen.queryByTestId("admin-async-error") ?? screen.queryByText("No summary yet.")
      ).not.toBeNull()
    );
    expect(screen.queryByText("No summary yet.")).toBeNull();
    expect(screen.queryByTestId("admin-app-session-ai-ask")).toBeNull();
    expect(screen.getByTestId("admin-async-error")).toBeInTheDocument();

    vi.mocked(AppInsightsAiService.notes).mockResolvedValue([note({})]);
    fireEvent.click(screen.getByTestId("admin-async-retry"));
    expect((await screen.findByTestId("admin-app-session-ai-summary")).textContent).toBe(
      "Filled the checklist."
    );
  });

  it("says how much of the recording the summary covers", async () => {
    vi.mocked(AppInsightsAiService.notes).mockResolvedValue([
      note({ extent: { chunks: 2, durationMs: 60_000 } })
    ]);
    renderSummary(ended);
    expect((await screen.findByTestId("admin-app-session-ai-extent")).textContent).toBe(
      "Covers the first 1:00 of 4:12."
    );
    expect(AppReplaysService.get).not.toHaveBeenCalled();
  });

  it("offers to summarize again once the recording ended with more than the summary read", async () => {
    vi.mocked(AppInsightsAiService.notes).mockResolvedValue([
      note({ extent: { chunks: 2, durationMs: 60_000 } })
    ]);
    vi.mocked(AppInsightsAiService.ask).mockResolvedValue({
      queued: true,
      kind: "session",
      key: "rec-1"
    });
    renderSummary(ended);
    const again = await screen.findByTestId("admin-app-session-ai-ask");
    expect(again.textContent).toBe("Summarize again");
    fireEvent.click(again);
    await waitFor(() =>
      expect(AppInsightsAiService.ask).toHaveBeenCalledWith(
        "acme",
        "ops",
        { kind: "session", recordingId: "rec-1" },
        "production"
      )
    );
  });

  it("offers it on a live recording only once it has grown by a quarter", async () => {
    const live = (chunks: number) =>
      summary({ chunks, durationMs: 130_000, endedAt: minutesAgo(0.1) });
    vi.mocked(AppInsightsAiService.notes).mockResolvedValue([
      note({ extent: { chunks: 8, durationMs: 100_000 } })
    ]);
    renderSummary(live(9));
    await screen.findByTestId("admin-app-session-ai-extent");
    expect(screen.queryByTestId("admin-app-session-ai-ask")).toBeNull();
    cleanup();
    renderSummary(live(10));
    expect((await screen.findByTestId("admin-app-session-ai-ask")).textContent).toBe(
      "Summarize again"
    );
  });

  it("says the extent of an older summary is unknown, and does not offer it again", async () => {
    vi.mocked(AppInsightsAiService.notes).mockResolvedValue([note({})]);
    renderSummary(summary({ chunks: 300, durationMs: 3_180_000 }));
    expect((await screen.findByTestId("admin-app-session-ai-extent")).textContent).toBe(
      "How much of the session this covers is unknown."
    );
    expect(screen.queryByTestId("admin-app-session-ai-ask")).toBeNull();
  });

  it("says a summary covers it all when it read every chunk", async () => {
    vi.mocked(AppInsightsAiService.notes).mockResolvedValue([
      note({ extent: { chunks: 3, durationMs: 252_000 } })
    ]);
    renderSummary(ended);
    expect((await screen.findByTestId("admin-app-session-ai-extent")).textContent).toBe(
      "Covers all 4:12 recorded."
    );
    expect(screen.queryByTestId("admin-app-session-ai-ask")).toBeNull();
  });
});
