// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { FailureGroup, QueueRow } from "@/services/api/internalJobs";
import { causeId } from "../../failureCauses";
import { LiveProvider } from "../../LiveContext";
import { FailureBrowser } from ".";

const group = (over: Partial<FailureGroup>): FailureGroup => ({
  task_type: "custom",
  workspace_id: "w-demo",
  workspace_name: "Demo",
  org_id: "o",
  org_name: "Local",
  signature: "# of # rollups failed",
  latest_error: "27 of 30 rollups failed",
  occurrences: 800,
  dead: 0,
  first_seen: "2026-11-25T00:00:00Z",
  last_seen: "2026-12-02T00:00:00Z",
  latest_task_id: "t",
  ...over
});

const job = (over: Partial<QueueRow>): QueueRow => ({
  task_id: "t-1",
  run_id: "r-1",
  queue_status: "failed",
  worker_id: null,
  claim_count: 1,
  max_claims: 3,
  last_heartbeat: null,
  claimed_at: null,
  created_at: "2026-12-02T00:00:00Z",
  updated_at: "2026-12-02T00:00:00Z",
  task_type: "custom",
  spec: null,
  workspace_id: "w-demo",
  workspace_name: "Demo",
  org_id: "o",
  org_name: "Local",
  run_status: "failed",
  run_error_message: "27 of 30 rollups failed",
  originating_user_email: null,
  ...over
});

// The dev shape: one fault in two workspaces, plus an unrelated failure in one of them.
const groups = [
  group({}),
  group({ workspace_id: "w-globex", workspace_name: "Globex", occurrences: 790 }),
  group({ signature: "connection refused", latest_error: "connection refused", occurrences: 3 })
];
const jobs = [
  job({ task_id: "a" }),
  job({
    task_id: "b",
    workspace_id: "w-globex",
    workspace_name: "Globex",
    run_error_message: "26 of 30 rollups failed"
  }),
  job({ task_id: "c", run_error_message: "connection refused" })
];

vi.mock("@/hooks/api/internalJobs", () => ({
  useFailureGroups: () => ({ data: { days: 7, groups }, isPending: false, isError: false }),
  useRecentFailures: () => recentQuery.current,
  useReenqueueDead: () => ({ mutate: vi.fn(), isPending: false }),
  useDeleteDead: () => ({ mutate: vi.fn(), isPending: false })
}));

const ROLLUPS = causeId("custom", "# of # rollups failed");

// The recent failures are a second fetch; a test may swap what it answers.
type RecentQuery = {
  data: QueueRow[] | undefined;
  isPending: boolean;
  isError: boolean;
  error?: unknown;
};
const answered: RecentQuery = { data: jobs, isPending: false, isError: false };
const recentQuery: { current: RecentQuery } = { current: answered };

const Harness = () => {
  const { search } = useLocation();
  return (
    <LiveProvider>
      <FailureBrowser />
      <output data-testid='search'>{search}</output>
    </LiveProvider>
  );
};

const renderAt = (url: string) =>
  render(
    <MemoryRouter initialEntries={[url]}>
      <Routes>
        <Route path='/admin/internal-jobs' element={<Harness />} />
      </Routes>
    </MemoryRouter>
  );

const column = (id: string) => screen.queryByTestId(`admin-internal-jobs-browser-column-${id}`);

describe("FailureBrowser", () => {
  afterEach(() => {
    cleanup();
    recentQuery.current = answered;
  });

  it("states a fault that reached two workspaces once, in the full-width list", () => {
    renderAt("/admin/internal-jobs");
    const list = within(screen.getByTestId("admin-internal-jobs-causes-list"));
    expect(list.getAllByText("27 of 30 rollups failed")).toHaveLength(1);
    expect(list.getByText("1,590×")).toBeTruthy();
    expect(list.getByText("2 workspaces")).toBeTruthy();
    // The tiers wait for a cause: with none, the list has the browser's whole width.
    expect(column("causes")).toBeNull();
    expect(column("jobs")).toBeNull();
  });

  it("names the window on every number above the browser", () => {
    renderAt(`/admin/internal-jobs?cause=${ROLLUPS}`);
    const kpis = screen.getByTestId("admin-internal-jobs-failing-kpis");
    expect(screen.getByTestId("admin-internal-jobs-failing-kpis-causes-value").textContent).toBe(
      "2"
    );
    expect(screen.getByTestId("admin-internal-jobs-failing-kpis-failures-value").textContent).toBe(
      "1,593"
    );
    for (const id of ["causes", "failures", "workspaces", "dead"])
      expect(
        within(kpis).getByTestId(`admin-internal-jobs-failing-kpis-${id}`).textContent
      ).toContain("last 7 days");
  });

  it("opening a cause lists its jobs in every workspace, and only its jobs", () => {
    renderAt("/admin/internal-jobs?q=demo");
    fireEvent.click(screen.getByTestId(`admin-internal-jobs-cause-row-${ROLLUPS}`));
    // The console's own search is carried, not dropped.
    expect(screen.getByTestId("search").textContent).toBe(`?q=demo&cause=${ROLLUPS}`);
    const ids = within(column("jobs") as HTMLElement)
      .getAllByRole("option")
      .map((o) => o.getAttribute("data-row-id"));
    expect(ids).toEqual(["a", "b"]);
    expect(screen.getByTestId("admin-internal-jobs-cause-workspaces").children).toHaveLength(2);
  });

  it("a job opens its debug panel, and another cause drops it", () => {
    renderAt(`/admin/internal-jobs?cause=${ROLLUPS}`);
    fireEvent.click(screen.getByTestId("admin-internal-jobs-browser-row-jobs-b"));
    expect(screen.getByTestId("search").textContent).toBe(`?cause=${ROLLUPS}&job=b`);
    expect(screen.getByTestId("admin-internal-jobs-job-detail")).toBeTruthy();

    fireEvent.click(
      screen.getByTestId(
        `admin-internal-jobs-browser-row-causes-${causeId("custom", "connection refused")}`
      )
    );
    expect(screen.getByTestId("search").textContent).not.toContain("job=");
  });

  // Below `lg` the columns are hidden (CSS jsdom does not apply), so the pane itself must
  // reach every tier: the causes from the list, the jobs from a cause.
  it("lists the causes and a cause's jobs in the pane, for widths without the rail", () => {
    renderAt("/admin/internal-jobs");
    const causeLink = screen.getByTestId(`admin-internal-jobs-cause-row-${ROLLUPS}`);
    expect(causeLink.getAttribute("href")).toBe(`/admin/internal-jobs?cause=${ROLLUPS}`);
    fireEvent.click(causeLink);
    const jobs = within(screen.getByTestId("admin-internal-jobs-jobs-fallback"))
      .getAllByRole("link")
      .map((a) => a.getAttribute("href"));
    expect(jobs).toEqual([
      `/admin/internal-jobs?cause=${ROLLUPS}&job=a`,
      `/admin/internal-jobs?cause=${ROLLUPS}&job=b`
    ]);
  });

  it("links a cause's workspaces and orgs to their consoles", () => {
    renderAt(`/admin/internal-jobs?cause=${ROLLUPS}`);
    const hrefs = within(screen.getByTestId("admin-internal-jobs-cause-workspaces"))
      .getAllByRole("link")
      .map((a) => a.getAttribute("href"));
    expect(hrefs).toContain("/admin/workspaces/w-demo");
    expect(hrefs.some((h) => h?.startsWith("/admin/orgs/"))).toBe(true);
  });

  // F3 on #4836: `data ?? []` drew a server that did not answer as a cause with no jobs.
  it("a failed recent-failures read says it failed, never 'no jobs'", () => {
    recentQuery.current = {
      data: undefined,
      isPending: false,
      isError: true,
      error: new Error("boom")
    };
    renderAt(`/admin/internal-jobs?cause=${ROLLUPS}`);
    expect(screen.queryByText("None among the latest failures.")).toBeNull();
    expect(screen.getAllByTestId("admin-async-error").length).toBeGreaterThan(0);
    expect(screen.getByTestId("admin-internal-jobs-cause-sentence").textContent).not.toContain(
      "of the latest"
    );
  });

  it("a recent-failures read still in flight shows loading, not an empty column", () => {
    recentQuery.current = { data: undefined, isPending: true, isError: false };
    renderAt(`/admin/internal-jobs?cause=${ROLLUPS}`);
    expect(screen.queryByText("None among the latest failures.")).toBeNull();
    expect(screen.getAllByTestId("admin-async-loading").length).toBeGreaterThan(0);
    expect(screen.getByTestId("admin-internal-jobs-cause-sentence").textContent).not.toContain(
      "of the latest"
    );
  });

  it("says a stale cause link is stale", () => {
    renderAt("/admin/internal-jobs?cause=gone");
    expect(screen.getByTestId("admin-internal-jobs-missing-cause")).toBeTruthy();
  });
});
