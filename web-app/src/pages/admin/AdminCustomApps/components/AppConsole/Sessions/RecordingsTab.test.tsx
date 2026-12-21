// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { REPLAY_LIST_LIMIT } from "@/hooks/api/customApps/useAppReplays";
import { AppReplaysService } from "@/services/api/appReplays";
import { CustomAppsService } from "@/services/api/customApps";
import type { CustomApp } from "@/types/apps";

vi.mock("@/services/api/appReplays", () => ({
  AppReplaysService: { list: vi.fn(), facets: vi.fn() },
  NO_REPLAY_FILTERS: { userId: "", path: "", device: "", buildId: "", tag: "" }
}));
vi.mock("@/services/api/customApps", () => ({
  CustomAppsService: { listBuilds: vi.fn() }
}));

import { summary } from "./__tests__/fakeRrweb";
import { RecordingsTab } from "./RecordingsTab";

const app = { id: "app-1", name: "Ops", org_slug: "acme", slug: "ops" } as CustomApp;
const list = vi.mocked(AppReplaysService.list);

const renderTab = () =>
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <RecordingsTab
        app={app}
        environment='production'
        scope={{ label: "Production" }}
        recording={null}
        onSelect={() => {}}
      />
    </QueryClientProvider>
  );

beforeEach(() => {
  vi.mocked(AppReplaysService.facets).mockResolvedValue({
    people: [],
    screens: [],
    devices: [],
    versions: [],
    tags: []
  });
  vi.mocked(CustomAppsService.listBuilds).mockResolvedValue({ builds: [] });
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

const calmWeek = () =>
  Array.from({ length: REPLAY_LIST_LIMIT }, (_, i) => summary({ recordingId: `calm-${i}` }));

describe("RecordingsTab: with problems", () => {
  it("asks the server for the sessions with problems, so one past the newest hundred is found", async () => {
    // The newest hundred are calm; the server, narrowing before its cap, finds an older one.
    list.mockImplementation(async (_org, _app, query) => ({
      replays: query.problems ? [summary({ recordingId: "rough", rageClicks: 2 })] : calmWeek()
    }));
    renderTab();
    await screen.findByTestId("admin-app-sessions-row-calm-0");
    fireEvent.click(screen.getByTestId("admin-app-sessions-filter-problems"));

    expect(await screen.findByTestId("admin-app-sessions-row-rough")).toBeInTheDocument();
    expect(list).toHaveBeenLastCalledWith(
      "acme",
      "ops",
      expect.objectContaining({ hours: 168, limit: REPLAY_LIST_LIMIT, problems: true })
    );
    expect(screen.queryByTestId("admin-app-sessions-row-calm-0")).toBeNull();
  });

  it("says no session in the window had a problem, not that nothing was recorded", async () => {
    list.mockImplementation(async (_org, _app, query) => ({
      replays: query.problems ? [] : [summary({ recordingId: "calm" })]
    }));
    renderTab();
    await screen.findByTestId("admin-app-sessions-row-calm");
    fireEvent.click(screen.getByTestId("admin-app-sessions-filter-problems"));

    await waitFor(() =>
      expect(screen.getByTestId("admin-app-sessions-filtered-empty")).toHaveTextContent(
        "No session in the last 7 days had a rage click, an error, a failed request or a dead click."
      )
    );
    expect(screen.queryByTestId("admin-app-sessions-empty")).toBeNull();
  });

  it("while the server looks for sessions with problems, shows the ones it has and says so", async () => {
    list.mockImplementation((_o, _a, query) =>
      query.problems
        ? new Promise(() => {})
        : Promise.resolve({
            replays: [...calmWeek().slice(1), summary({ recordingId: "rough", errors: 1 })]
          })
    );
    renderTab();
    await screen.findByTestId("admin-app-sessions-row-calm-1");
    fireEvent.click(screen.getByTestId("admin-app-sessions-filter-problems"));

    expect(await screen.findByTestId("admin-app-sessions-looking")).toHaveTextContent(
      "Looking further back for sessions with problems…"
    );
    expect(screen.getByTestId("admin-app-sessions-row-rough")).toBeInTheDocument();
    expect(screen.queryByTestId("admin-app-sessions-row-calm-1")).toBeNull();
    // Neither the whole list's cap nor a "with problems" cap: the list shown is neither.
    expect(screen.queryByTestId("admin-app-sessions-capped")).toBeNull();
    expect(screen.queryByTestId("admin-app-sessions-filtered-empty")).toBeNull();
  });

  it("turning it off never stands the list with problems in for the whole list", async () => {
    list.mockImplementation((_o, _a, query) => {
      if (query.problems) return Promise.resolve({ replays: [] });
      if (query.hours === 24) return new Promise(() => {});
      return Promise.resolve({ replays: [summary({ recordingId: "calm" })] });
    });
    renderTab();
    await screen.findByTestId("admin-app-sessions-row-calm");
    fireEvent.click(screen.getByTestId("admin-app-sessions-filter-problems"));
    await screen.findByTestId("admin-app-sessions-filtered-empty");
    const windowPicker = screen.getByTestId("admin-app-sessions-window");
    fireEvent.click(within(windowPicker).getByText("24h"));
    await waitFor(() =>
      expect(screen.getByTestId("admin-app-sessions-filtered-empty")).toHaveTextContent(
        "last 24 hours"
      )
    );
    fireEvent.click(screen.getByTestId("admin-app-sessions-filter-problems"));

    expect(await screen.findByTestId("admin-async-loading")).toBeInTheDocument();
    expect(screen.queryByTestId("admin-app-sessions-empty")).toBeNull();
    expect(screen.queryByTestId("admin-app-sessions-filtered-empty")).toBeNull();
  });

  it("says which list was capped", async () => {
    list.mockImplementation(async () => ({
      replays: Array.from({ length: REPLAY_LIST_LIMIT }, (_, i) =>
        summary({ recordingId: `rough-${i}`, errors: 1 })
      )
    }));
    renderTab();
    expect(await screen.findByTestId("admin-app-sessions-capped")).toHaveTextContent(
      `Listing the newest ${REPLAY_LIST_LIMIT} sessions in this window.`
    );
    fireEvent.click(screen.getByTestId("admin-app-sessions-filter-problems"));
    await waitFor(() =>
      expect(screen.getByTestId("admin-app-sessions-capped")).toHaveTextContent(
        `Listing the newest ${REPLAY_LIST_LIMIT} sessions with problems in this window.`
      )
    );
  });
});
