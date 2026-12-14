// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { AxiosError, type AxiosResponse } from "axios";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AppHeatmapsService, type Heatmap } from "@/services/api/appHeatmaps";
import { AppInsightsAiService, type InsightNote } from "@/services/api/appInsightsAi";
import { AppReplaysService } from "@/services/api/appReplays";
import type { CustomApp } from "@/types/apps";

vi.mock("@/services/api/appReplays", () => ({
  AppReplaysService: { list: vi.fn(), get: vi.fn(), deleteForUser: vi.fn(), live: vi.fn() }
}));
vi.mock("@/services/api/appHeatmaps", () => ({
  AppHeatmapsService: { screens: vi.fn(), heatmap: vi.fn() }
}));
vi.mock("@/services/api/appInsightsAi", () => ({
  AppInsightsAiService: { ask: vi.fn(), notes: vi.fn() }
}));
vi.mock("rrweb", async () => await import("./__tests__/fakeRrweb"));

import { Replayer, recording, summary } from "./__tests__/fakeRrweb";
import { SessionsPage } from "./index";

const app = { id: "app-1", name: "Ops", org_slug: "acme", slug: "ops" } as CustomApp;

const renderTab = (tab: string) =>
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <MemoryRouter initialEntries={[`/admin/apps/acme/ops/sessions?tab=${tab}`]}>
        <SessionsPage app={app} environment='production' scope={{ label: "Production" }} />
      </MemoryRouter>
    </QueryClientProvider>
  );

const heatmap: Heatmap = {
  path: "/checklists",
  columns: 100,
  rowPx: 16,
  cells: [{ x: 10, y: 3, count: 4 }],
  elements: [{ element: "div.card>button#save", clicks: 12, sessions: 5 }],
  scrollReports: 8,
  scrollReach: [1, 1, 0.9, 0.8, 0.7, 0.6, 0.5, 0.4, 0.3, 0.2],
  sample: { recordingId: "rec-1", atMs: 3000 }
};

const digest = (over: Partial<InsightNote> = {}): InsightNote => ({
  kind: "digest",
  key: "1700000000",
  createdAt: "2026-11-30T06:00:00Z",
  model: "claude-test",
  status: "done",
  body: {
    headline: "Photo uploads fail on tablets.",
    findings: [
      {
        title: "Upload fails",
        detail: "POST /api/photo answers 500.",
        screen: "/photos",
        sessions: ["r-7"]
      }
    ]
  },
  ...over
});

beforeEach(() => {
  vi.mocked(AppInsightsAiService.notes).mockResolvedValue([]);
});

afterEach(() => {
  vi.useRealTimers();
  cleanup();
  vi.clearAllMocks();
  Replayer.instances.length = 0;
});

describe("Heatmaps tab", () => {
  it("draws the busiest screen from its sample recording, with its elements and scroll reach", async () => {
    vi.mocked(AppHeatmapsService.screens).mockResolvedValue([
      { path: "/checklists", clicks: 40, sessions: 9 },
      { path: "/photos", clicks: 3, sessions: 2 }
    ]);
    vi.mocked(AppHeatmapsService.heatmap).mockResolvedValue(heatmap);
    vi.mocked(AppReplaysService.get).mockResolvedValue(recording(summary()));
    renderTab("heatmaps");
    expect(await screen.findByTestId("admin-app-heatmap-stage")).toBeInTheDocument();
    expect(AppHeatmapsService.heatmap).toHaveBeenCalledWith("acme", "ops", "/checklists", {
      device: "any",
      hours: 168,
      environment: "production"
    });
    // Paused at the sample's click, 2 s into the recording, with no skipping.
    const player = Replayer.instances.at(-1) as Replayer;
    expect(player.pause).toHaveBeenCalledWith(2000);
    expect(player.config.skipInactive).toBe(false);
    expect(screen.getByText("div.card>button#save")).toBeInTheDocument();
    expect(screen.getByTestId("admin-app-heatmap-scroll")).toBeInTheDocument();
    expect(screen.getByTestId("admin-app-heatmap-layer")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("radio", { name: "Tablet" }));
    await waitFor(() =>
      expect(AppHeatmapsService.screens).toHaveBeenLastCalledWith("acme", "ops", {
        device: "tablet",
        hours: 168,
        environment: "production"
      })
    );
  });

  it("explains that heatmaps come from session replay when nothing was clicked", async () => {
    vi.mocked(AppHeatmapsService.screens).mockResolvedValue([]);
    renderTab("heatmaps");
    const empty = await screen.findByTestId("admin-app-heatmaps-empty");
    expect(empty.textContent).toContain("session replay");
    expect(AppHeatmapsService.heatmap).not.toHaveBeenCalled();
  });

  it("says the observability store is missing on a 501", async () => {
    vi.mocked(AppHeatmapsService.screens).mockRejectedValue(
      new AxiosError("x", "E", undefined, undefined, { status: 501, data: {} } as AxiosResponse)
    );
    renderTab("heatmaps");
    expect(await screen.findByTestId("admin-app-sessions-unconfigured")).toBeInTheDocument();
  });
});

describe("Live tab", () => {
  it("counts who is in the app by screen, and watches one live from the newest event", async () => {
    vi.mocked(AppReplaysService.live).mockResolvedValue([
      {
        recordingId: "rec-1",
        userId: "u-1",
        userEmail: "ana@acme.test",
        startedAt: "2026-11-30T10:00:00Z",
        lastSeenAt: "2026-11-30T10:05:00Z",
        currentPath: "/checklists",
        viewportWidth: 820
      },
      {
        recordingId: "rec-2",
        userId: "u-2",
        userEmail: "bo@acme.test",
        startedAt: "2026-11-30T10:01:00Z",
        lastSeenAt: "2026-11-30T10:05:00Z",
        currentPath: "/checklists",
        viewportWidth: 390
      }
    ]);
    const first = recording(summary());
    const next = {
      ...first,
      events: [{ type: 3, timestamp: 9000, data: {} }] as typeof first.events,
      lastSeq: 4
    };
    vi.mocked(AppReplaysService.get).mockResolvedValueOnce(first).mockResolvedValue(next);
    // Fake timers that still move with real time, so the five-second poll can be skipped.
    vi.useFakeTimers({ shouldAdvanceTime: true });
    renderTab("live");
    const kpis = await screen.findByTestId("admin-app-live-kpis");
    expect(kpis.textContent).toContain("2 people");
    expect(
      within(screen.getByTestId("admin-app-live-screens")).getByText("/checklists")
    ).toBeInTheDocument();

    fireEvent.click(screen.getByTestId("admin-app-live-watch-rec-1"));
    expect(await screen.findByTestId("admin-app-live-status")).toHaveTextContent(
      "about 20 seconds behind"
    );
    const player = Replayer.instances.at(-1) as Replayer;
    expect(player.config.liveMode).toBe(true);
    await waitFor(() => expect(player.startLive).toHaveBeenCalledWith(5000));
    expect(player.addEvent).toHaveBeenCalledTimes(first.events.length);
    expect(AppReplaysService.get).toHaveBeenCalledWith("acme", "ops", "rec-1", "production", {
      sinceSeq: null,
      live: true
    });

    // Five seconds on, the next read asks only for the chunks after the last one read.
    await act(() => vi.advanceTimersByTimeAsync(5000));
    await waitFor(() => expect(player.addEvent).toHaveBeenCalledTimes(first.events.length + 1));
    expect(AppReplaysService.get).toHaveBeenLastCalledWith("acme", "ops", "rec-1", "production", {
      sinceSeq: 3,
      live: true
    });
    expect(player.startLive).toHaveBeenCalledTimes(1);
  });
});

describe("Insights tab", () => {
  it("shows the latest digest with the sessions each finding cites", async () => {
    vi.mocked(AppInsightsAiService.notes).mockImplementation(async (_o, _a, q) =>
      q.kind === "digest" && !q.key ? [digest()] : []
    );
    renderTab("insights");
    expect((await screen.findByTestId("admin-app-insights-digest-headline")).textContent).toBe(
      "Photo uploads fail on tablets."
    );
    const cited = screen.getByTestId("admin-app-insights-cited");
    expect(cited.getAttribute("href")).toBe("/admin/apps/acme/ops/sessions?recording=r-7");
    expect(screen.getByTestId("admin-app-insight-meta").textContent).toContain("claude-test");
  });

  it("says plainly why a digest was not written", async () => {
    vi.mocked(AppInsightsAiService.notes).mockImplementation(async (_o, _a, q) =>
      q.kind === "digest" && !q.key
        ? [
            digest({
              status: "skipped",
              body: { reason: "no model is configured for this deployment" }
            })
          ]
        : []
    );
    renderTab("insights");
    expect((await screen.findByTestId("admin-app-insight-not-written")).textContent).toContain(
      "no model is configured for this deployment"
    );
  });

  it("asks a question over the window picked, and shows the answer with its sessions", async () => {
    vi.mocked(AppInsightsAiService.ask).mockResolvedValue({
      queued: true,
      kind: "ask",
      key: "q-1"
    });
    vi.mocked(AppInsightsAiService.notes).mockImplementation(async (_o, _a, q) =>
      q.kind === "ask" && q.key === "q-1"
        ? [
            {
              kind: "ask",
              key: "q-1",
              createdAt: "2026-11-30T12:00:00Z",
              model: "claude-test",
              status: "done",
              body: { answer: "On /photos, after the upload.", sessions: ["r-3"] }
            }
          ]
        : []
    );
    renderTab("insights");
    fireEvent.change(await screen.findByTestId("admin-app-insights-question"), {
      target: { value: "Where do people give up?" }
    });
    fireEvent.click(screen.getByTestId("admin-app-insights-ask-submit"));
    const answer = await screen.findByTestId("admin-app-insights-answer");
    expect(answer.textContent).toContain("On /photos, after the upload.");
    expect(AppInsightsAiService.ask).toHaveBeenCalledWith(
      "acme",
      "ops",
      { kind: "ask", hours: 168, question: "Where do people give up?" },
      "production"
    );
    expect(within(answer).getByTestId("admin-app-insights-answer-cited").getAttribute("href")).toBe(
      "/admin/apps/acme/ops/sessions?recording=r-3"
    );
  });
});
