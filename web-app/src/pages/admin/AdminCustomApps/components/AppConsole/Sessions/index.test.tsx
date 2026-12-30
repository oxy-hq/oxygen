// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { AxiosError, type AxiosResponse } from "axios";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { AppFormsService } from "@/services/api/appForms";
import { AppInsightsAiService, type InsightNote } from "@/services/api/appInsightsAi";
import { AppReplaysService, type ReplayFacets } from "@/services/api/appReplays";
import { CustomAppsService } from "@/services/api/customApps";
import type { AppBuild, CustomApp } from "@/types/apps";

vi.mock("@/services/api/appReplays", () => ({
  AppReplaysService: {
    list: vi.fn(),
    get: vi.fn(),
    deleteForUser: vi.fn(),
    live: vi.fn(),
    facets: vi.fn()
  },
  NO_REPLAY_FILTERS: { userId: "", path: "", device: "", buildId: "", tag: "" }
}));
vi.mock("@/services/api/appInsightsAi", () => ({
  AppInsightsAiService: { ask: vi.fn(), notes: vi.fn() }
}));
vi.mock("@/services/api/customApps", () => ({
  CustomAppsService: { listBuilds: vi.fn() }
}));
vi.mock("@/services/api/appForms", () => ({
  AppFormsService: { forms: vi.fn(), fields: vi.fn() }
}));
vi.mock("rrweb", async () => await import("./__tests__/fakeRrweb"));

import { Replayer, recording, summary } from "./__tests__/fakeRrweb";
import { SessionsPage } from "./index";

const app = { id: "app-1", name: "Ops", org_slug: "acme", slug: "ops" } as CustomApp;

const status = (code: number) =>
  new AxiosError("failed", "ERR_BAD_RESPONSE", undefined, undefined, {
    status: code,
    data: { error: "observability is not configured" }
  } as AxiosResponse);

const renderPage = (query = "") =>
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <MemoryRouter initialEntries={[`/admin/apps/acme/ops/sessions${query}`]}>
        <SessionsPage app={app} environment='production' scope={{ label: "Production" }} />
      </MemoryRouter>
    </QueryClientProvider>
  );

const openRow = async (id: string) =>
  fireEvent.click(
    within(await screen.findByTestId(`admin-app-sessions-row-${id}`)).getByRole("button")
  );

const sessionNote = (body: unknown, createdAt = "2026-11-30T11:00:00Z"): InsightNote => ({
  kind: "session",
  key: "rec-1",
  createdAt,
  model: "claude-test",
  status: "done",
  body
});

const NO_FACETS: ReplayFacets = { people: [], screens: [], devices: [], versions: [], tags: [] };

// Radix's Select reaches for pointer-capture and scrollIntoView, neither of which jsdom
// implements. Without them the trigger click throws instead of opening the listbox.
beforeAll(() => {
  Element.prototype.hasPointerCapture ??= () => false;
  Element.prototype.setPointerCapture ??= () => {};
  Element.prototype.releasePointerCapture ??= () => {};
  Element.prototype.scrollIntoView ??= () => {};
});

beforeEach(() => {
  vi.mocked(AppInsightsAiService.notes).mockResolvedValue([]);
  vi.mocked(AppReplaysService.facets).mockResolvedValue(NO_FACETS);
  // `summary()` sessions ran build row "b-1", published as `pulse-r4-5aef289ebb37`.
  vi.mocked(CustomAppsService.listBuilds).mockResolvedValue({
    builds: [{ id: "b-1", build_id: "pulse-r4-5aef289ebb37" } as AppBuild]
  });
});

afterEach(() => {
  vi.useRealTimers();
  cleanup();
  vi.clearAllMocks();
  Replayer.instances.length = 0;
});

describe("Sessions page: recordings", () => {
  // A calm session, one with rage clicks and a failed request, and one with dead clicks.
  const troubledList = () =>
    vi.mocked(AppReplaysService.list).mockResolvedValue({
      replays: [
        summary({ recordingId: "calm" }),
        summary({ recordingId: "rough", rageClicks: 2, networkErrors: 1, reason: "2 rage clicks" }),
        summary({ recordingId: "dead", deadClicks: 3, reason: "3 dead clicks" })
      ]
    });

  it("lists sessions and badges only the trouble each had", async () => {
    troubledList();
    renderPage();
    const calm = await screen.findByTestId("admin-app-sessions-row-calm");
    expect(within(calm).getByText("4:12")).toBeInTheDocument();
    expect(within(calm).queryByText(/rage click|failed request|error|dead click/)).toBeNull();
    const rough = screen.getByTestId("admin-app-sessions-row-rough-problems");
    expect(within(rough).getByText("2 rage clicks")).toBeInTheDocument();
    expect(within(rough).getByText("1 failed request")).toBeInTheDocument();
    expect(within(rough).queryByText(/\berrors?\b/)).toBeNull();
  });

  it("badges dead clicks and says why a session is worth watching", async () => {
    troubledList();
    renderPage();
    const dead = await screen.findByTestId("admin-app-sessions-row-dead-problems");
    expect(within(dead).getByText("3 dead clicks")).toBeInTheDocument();
    expect(screen.getByTestId("admin-app-sessions-row-dead-reason").textContent).toBe(
      "3 dead clicks"
    );
    expect(screen.queryByTestId("admin-app-sessions-row-calm-reason")).toBeNull();
  });

  it("narrows to sessions with problems", async () => {
    troubledList();
    renderPage();
    await screen.findByTestId("admin-app-sessions-row-calm");
    fireEvent.click(screen.getByTestId("admin-app-sessions-filter-problems"));
    expect(screen.queryByTestId("admin-app-sessions-row-calm")).toBeNull();
    expect(screen.getByTestId("admin-app-sessions-row-rough")).toBeInTheDocument();
    expect(screen.getByTestId("admin-app-sessions-row-dead")).toBeInTheDocument();
  });

  it("orders by what is worth watching when asked", async () => {
    vi.mocked(AppReplaysService.list).mockResolvedValue({
      replays: [
        summary({ recordingId: "a", score: 8 }),
        summary({ recordingId: "b", score: 60 }),
        summary({ recordingId: "c", score: 0 })
      ]
    });
    renderPage();
    await screen.findByTestId("admin-app-sessions-row-a");
    const rows = () =>
      [...document.querySelectorAll('[data-testid^="admin-app-sessions-row-"]')]
        .map((r) => r.getAttribute("data-testid") ?? "")
        .filter((id) => /^admin-app-sessions-row-[a-z]$/.test(id));
    expect(rows()).toEqual(["a", "b", "c"].map((id) => `admin-app-sessions-row-${id}`));
    fireEvent.click(screen.getByRole("radio", { name: "Worth watching first" }));
    expect(rows()).toEqual(["b", "a", "c"].map((id) => `admin-app-sessions-row-${id}`));
  });

  it("says the observability store is missing on a 501, not that nothing was recorded", async () => {
    vi.mocked(AppReplaysService.list).mockRejectedValue(status(501));
    renderPage();
    expect(await screen.findByTestId("admin-app-sessions-unconfigured")).toBeInTheDocument();
    expect(screen.queryByTestId("admin-app-sessions-empty")).toBeNull();
  });

  it("explains how an app turns recording on when there is nothing", async () => {
    vi.mocked(AppReplaysService.list).mockResolvedValue({ replays: [] });
    renderPage();
    const empty = await screen.findByTestId("admin-app-sessions-empty");
    expect(within(empty).getByText('"insights": { "replay": true }')).toBeInTheDocument();
    expect(empty.textContent).toContain("data-oxy-mask");
  });

  // The anchors `custom-app-session-insights.flow.test.yml` clicks and asserts on.
  it("names its five tabs by id and marks the open one", async () => {
    vi.mocked(AppReplaysService.list).mockResolvedValue({ replays: [] });
    renderPage();
    await screen.findByTestId("admin-app-sessions-empty");
    for (const id of ["recordings", "heatmaps", "forms", "live", "insights"]) {
      expect(screen.getByTestId(`admin-app-sessions-tabs-${id}`)).toBeInTheDocument();
    }
    expect(
      screen.getByTestId("admin-app-sessions-tabs-recordings").getAttribute("aria-current")
    ).toBe("page");
    fireEvent.click(screen.getByTestId("admin-app-sessions-tabs-insights"));
    await screen.findByTestId("admin-app-insights");
    expect(
      screen.getByTestId("admin-app-sessions-tabs-insights").getAttribute("aria-current")
    ).toBe("page");
    expect(
      screen.getByTestId("admin-app-sessions-tabs-recordings").getAttribute("aria-current")
    ).toBeNull();
  });

  it("opens the recording a link names, in Recordings, whatever tab it says", async () => {
    vi.mocked(AppReplaysService.list).mockResolvedValue({ replays: [] });
    vi.mocked(AppReplaysService.get).mockResolvedValue(recording(summary({ recordingId: "r-9" })));
    renderPage("?tab=insights&recording=r-9");
    expect(await screen.findByTestId("admin-app-session-stage")).toBeInTheDocument();
    expect(AppReplaysService.get).toHaveBeenCalledWith("acme", "ops", "r-9", "production");
    expect(screen.queryByTestId("admin-app-insights")).toBeNull();
  });

  it("plays a picked session, seeks from a moment, and takes the player down when it closes", async () => {
    const replay = summary();
    vi.mocked(AppReplaysService.list).mockResolvedValue({ replays: [replay] });
    vi.mocked(AppReplaysService.get).mockResolvedValue(recording(replay));
    renderPage();
    await openRow("rec-1");
    const stage = await screen.findByTestId("admin-app-session-stage");
    expect(stage.querySelector("iframe")).not.toBeNull();
    const player = Replayer.instances.at(-1) as Replayer;
    expect(screen.getByTestId("admin-app-session-notes").textContent).toContain("1 chunk missing");
    expect(screen.getByTestId("admin-app-session-clock").textContent).toBe("0:00 / 0:04");

    // The error 2 s in: a paused player is moved there and stays paused. rrweb is handed
    // half a millisecond past it, so the frame includes what happened at 2 s itself
    // (`replayFrame.ts`); the clock reads 0:02.
    fireEvent.click(screen.getByTestId("admin-app-session-moment-error"));
    expect(player.pause).toHaveBeenCalledWith(2000.5);
    expect(screen.getByTestId("admin-app-session-clock").textContent).toBe("0:02 / 0:04");
    fireEvent.click(screen.getByTestId("admin-app-session-play"));
    expect(player.play).toHaveBeenCalledWith(2000.5);

    // Unmounting destroys the replayer, which takes its iframe out of the stage, and
    // its listeners come off first.
    await act(async () => cleanup());
    expect(player.destroyed).toBe(true);
    expect(player.listeners.size).toBe(0);
    expect(stage.querySelector("iframe")).toBeNull();
  });

  it("asks before deleting a person's recordings, then deletes them and closes the player", async () => {
    const replay = summary();
    vi.mocked(AppReplaysService.list).mockResolvedValue({ replays: [replay] });
    vi.mocked(AppReplaysService.get).mockResolvedValue(recording(replay));
    vi.mocked(AppReplaysService.deleteForUser).mockResolvedValue({ deletedChunks: 3 });
    renderPage();
    await openRow("rec-1");
    fireEvent.click(await screen.findByTestId("admin-app-session-delete"));
    expect(AppReplaysService.deleteForUser).not.toHaveBeenCalled();
    fireEvent.click(screen.getByTestId("admin-app-session-delete-confirm-yes"));
    await waitFor(() => expect(screen.queryByTestId("admin-app-session-dialog")).toBeNull());
    expect(AppReplaysService.deleteForUser).toHaveBeenCalledWith("acme", "ops", replay.userId);
    expect(screen.queryByTestId("admin-app-session-stage")).toBeNull();
  });

  it("plays a session in a dialog, and closing the dialog takes the player down", async () => {
    const replay = summary();
    vi.mocked(AppReplaysService.list).mockResolvedValue({ replays: [replay] });
    vi.mocked(AppReplaysService.get).mockResolvedValue(recording(replay));
    renderPage();
    await openRow("rec-1");
    const dialog = await screen.findByTestId("admin-app-session-dialog");
    expect(within(dialog).getByTestId("admin-app-session-stage")).toBeInTheDocument();
    const player = Replayer.instances.at(-1) as Replayer;

    fireEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByTestId("admin-app-session-dialog")).toBeNull());
    expect(player.destroyed).toBe(true);
    // The row is no longer the picked one: the pick was the dialog.
    expect(
      within(screen.getByTestId("admin-app-sessions-row-rec-1")).getByRole("button")
    ).toHaveAttribute("aria-pressed", "false");
  });

  it("names the app version each session ran, by the id its build was published as", async () => {
    const replay = summary();
    const pruned = summary({ recordingId: "old", buildId: "9f3c2a10-0000-4000-8000-000000000000" });
    vi.mocked(AppReplaysService.list).mockResolvedValue({ replays: [replay, pruned] });
    vi.mocked(AppReplaysService.get).mockResolvedValue(recording(replay));
    renderPage();
    expect(
      await screen.findByText("pulse-r4-5aef289ebb37", {
        selector: "[data-testid='admin-app-sessions-row-rec-1-version']"
      })
    ).toBeInTheDocument();
    // A build gone from the history is named by the start of its uuid.
    expect(screen.getByTestId("admin-app-sessions-row-old-version")).toHaveTextContent("9f3c2a10");

    await openRow("rec-1");
    expect(await screen.findByTestId("admin-app-session-version")).toHaveTextContent(
      "version pulse-r4-5aef289ebb37"
    );
  });
});

describe("Sessions page: AI summary in the player", () => {
  it("shows a summary written before without asking, and seeks from its notes", async () => {
    const replay = summary();
    vi.mocked(AppReplaysService.list).mockResolvedValue({ replays: [replay] });
    vi.mocked(AppReplaysService.get).mockResolvedValue(recording(replay));
    vi.mocked(AppInsightsAiService.notes).mockResolvedValue([
      sessionNote({ summary: "Filled the checklist.", notes: [{ at: "0:02", note: "An error." }] })
    ]);
    renderPage();
    await openRow("rec-1");
    expect((await screen.findByTestId("admin-app-session-ai-summary")).textContent).toBe(
      "Filled the checklist."
    );
    expect(AppInsightsAiService.notes).toHaveBeenCalledWith("acme", "ops", {
      kind: "session",
      key: "rec-1",
      environment: "production"
    });
    expect(AppInsightsAiService.ask).not.toHaveBeenCalled();
    expect(screen.queryByTestId("admin-app-session-ai-ask")).toBeNull();
    fireEvent.click(screen.getByTestId("admin-app-session-ai-note"));
    expect((Replayer.instances.at(-1) as Replayer).pause).toHaveBeenCalledWith(2000.5);
  });

  it("offers Try again on a note that failed, and asks for the session again", async () => {
    const replay = summary();
    vi.mocked(AppReplaysService.list).mockResolvedValue({ replays: [replay] });
    vi.mocked(AppReplaysService.get).mockResolvedValue(recording(replay));
    vi.mocked(AppInsightsAiService.ask).mockResolvedValue({
      queued: true,
      kind: "session",
      key: "rec-1"
    });
    vi.mocked(AppInsightsAiService.notes).mockResolvedValue([
      { ...sessionNote({ reason: "the call to the model failed (auth)" }), status: "failed" }
    ]);
    renderPage();
    await openRow("rec-1");
    // The failed note has loaded once the button offers a retry.
    await waitFor(() =>
      expect(screen.getByTestId("admin-app-session-ai-ask").textContent).toContain("Try again")
    );
    fireEvent.click(screen.getByTestId("admin-app-session-ai-ask"));
    await waitFor(() =>
      expect(AppInsightsAiService.ask).toHaveBeenCalledWith(
        "acme",
        "ops",
        { kind: "session", recordingId: "rec-1" },
        "production"
      )
    );
  });

  it("asks for a summary, then reads it once it is written", async () => {
    const replay = summary();
    vi.mocked(AppReplaysService.list).mockResolvedValue({ replays: [replay] });
    vi.mocked(AppReplaysService.get).mockResolvedValue(recording(replay));
    vi.mocked(AppInsightsAiService.ask).mockResolvedValue({
      queued: true,
      kind: "session",
      key: "rec-1"
    });
    // Fake timers that still move with real time, so the three-second poll can be skipped.
    vi.useFakeTimers({ shouldAdvanceTime: true });
    renderPage();
    await openRow("rec-1");
    fireEvent.click(await screen.findByTestId("admin-app-session-ai-ask"));
    await screen.findByTestId("admin-app-insight-writing");
    expect(AppInsightsAiService.ask).toHaveBeenCalledWith(
      "acme",
      "ops",
      { kind: "session", recordingId: "rec-1" },
      "production"
    );
    vi.mocked(AppInsightsAiService.notes).mockResolvedValue([sessionNote({ summary: "Done." })]);
    // The next read, three seconds on, finds it.
    await act(() => vi.advanceTimersByTimeAsync(3000));
    await waitFor(() =>
      expect(screen.getByTestId("admin-app-session-ai-summary")).toBeInTheDocument()
    );
    expect(screen.queryByTestId("admin-app-insight-writing")).toBeNull();
  });
});

describe("Sessions page: filters, tags and the address", () => {
  const facets: ReplayFacets = {
    ...NO_FACETS,
    people: [{ value: "u-ana", label: "ana@acme.test", sessions: 3 }],
    tags: [{ value: "store=7", label: "store=7", sessions: 2 }]
  };

  it("offers only the filters the window has values for, and narrows the list by one", async () => {
    vi.mocked(AppReplaysService.facets).mockResolvedValue(facets);
    vi.mocked(AppReplaysService.list).mockResolvedValue({ replays: [summary()] });
    renderPage();
    await screen.findByTestId("admin-app-sessions-filters");
    expect(screen.getByTestId("admin-app-sessions-filter-userId")).toBeInTheDocument();
    expect(screen.getByTestId("admin-app-sessions-filter-tag")).toBeInTheDocument();
    expect(screen.queryByTestId("admin-app-sessions-filter-path")).toBeNull();

    await userEvent.click(screen.getByTestId("admin-app-sessions-filter-tag"));
    await userEvent.click(await screen.findByRole("option", { name: "store=7 · 2" }));
    await waitFor(() =>
      expect(AppReplaysService.list).toHaveBeenLastCalledWith(
        "acme",
        "ops",
        expect.objectContaining({
          filters: expect.objectContaining({ tag: "store=7", userId: "" })
        })
      )
    );
    // Clearing goes back to the whole window: a list already read, so from the cache.
    fireEvent.click(screen.getByTestId("admin-app-sessions-filters-clear"));
    await waitFor(() =>
      expect(screen.getByTestId("admin-app-sessions-filter-tag")).toHaveTextContent("Any tag")
    );
    expect(screen.queryByTestId("admin-app-sessions-filters-clear")).toBeNull();
  });

  it("says a filter matched nothing rather than that nothing was recorded", async () => {
    vi.mocked(AppReplaysService.facets).mockResolvedValue(facets);
    vi.mocked(AppReplaysService.list)
      .mockResolvedValueOnce({ replays: [summary()] })
      .mockResolvedValue({ replays: [] });
    renderPage();
    await userEvent.click(await screen.findByTestId("admin-app-sessions-filter-userId"));
    await userEvent.click(await screen.findByRole("option", { name: "ana@acme.test · 3" }));
    expect(await screen.findByTestId("admin-app-sessions-filtered-none")).toBeInTheDocument();
    expect(screen.queryByTestId("admin-app-sessions-empty")).toBeNull();
  });

  it("shows a session's tags in the list, and its address and tags under the player", async () => {
    const replay = summary({ tags: ["store=7", "role=crew"], ip: "203.0.113.9" });
    vi.mocked(AppReplaysService.list).mockResolvedValue({ replays: [replay] });
    vi.mocked(AppReplaysService.get).mockResolvedValue(recording(replay));
    renderPage();
    expect(await screen.findByTestId("admin-app-sessions-row-rec-1-tags")).toHaveTextContent(
      "store=7 · role=crew"
    );
    await openRow("rec-1");
    expect(await screen.findByTestId("admin-app-session-ip")).toHaveTextContent("IP 203.0.113.9");
    expect(screen.getByTestId("admin-app-session-tags")).toHaveTextContent("store=7 · role=crew");
  });
});

describe("Sessions page: forms", () => {
  it("lists the forms with how many finished, and leads one form's fields with where people gave up", async () => {
    vi.mocked(AppFormsService.forms).mockResolvedValue([
      { path: "/temps", form: "temperature-log", started: 8, submitted: 6 },
      { path: "/receiving", form: "", started: 2, submitted: 0 }
    ]);
    vi.mocked(AppFormsService.fields).mockResolvedValue([
      {
        field: "fridge",
        sessions: 8,
        medianMs: 1200,
        leftBlank: 0,
        refilled: 1,
        dropOffs: 0,
        reachedMs: 0
      },
      {
        field: "temperature",
        sessions: 7,
        medianMs: 9000,
        leftBlank: 2,
        refilled: 3,
        dropOffs: 2,
        reachedMs: 1500
      }
    ]);
    renderPage("?tab=forms");
    const list = await screen.findByTestId("admin-app-forms-list");
    expect(within(list).getByTestId("admin-app-form-temperature-log")).toHaveTextContent(
      "75% finished · 6/8"
    );
    expect(within(list).getByTestId("admin-app-form-none")).toHaveTextContent(
      "Fields on /receiving"
    );
    expect(AppFormsService.fields).toHaveBeenCalledWith("acme", "ops", {
      hours: 168,
      environment: "production",
      path: "/temps",
      form: "temperature-log"
    });
    expect(await screen.findByTestId("admin-app-form-leak")).toHaveTextContent(
      "Most people who gave up left from temperature"
    );
    expect(screen.getByTestId("admin-app-form-field-temperature")).toHaveTextContent("88%");

    fireEvent.click(within(list).getByTestId("admin-app-form-none"));
    await waitFor(() =>
      expect(AppFormsService.fields).toHaveBeenLastCalledWith(
        "acme",
        "ops",
        expect.objectContaining({ path: "/receiving", form: "" })
      )
    );
  });

  it("says plainly when no form was used", async () => {
    vi.mocked(AppFormsService.forms).mockResolvedValue([]);
    renderPage("?tab=forms");
    expect(await screen.findByTestId("admin-app-forms-empty")).toHaveTextContent(
      "No form was used in production in the last 7 days."
    );
  });
});
