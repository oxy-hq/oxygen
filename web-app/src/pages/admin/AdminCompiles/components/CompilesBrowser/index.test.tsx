// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { CompileRow, WorkspaceCompileRow } from "@/services/api/compiles";
import { useCompilesSelection } from "../../useCompilesSelection";
import { CompilesBrowser } from ".";

const ws = (over: Partial<WorkspaceCompileRow>): WorkspaceCompileRow => ({
  workspace_id: "w-demo",
  workspace_name: "Demo",
  org_name: "Local",
  workspace_path: null,
  current_revision_id: "r-1",
  current_status: "ready",
  current_git_sha: "abc",
  latest_revision_id: "r-1",
  latest_status: "ready",
  latest_started_at: "2026-12-01T00:00:00Z",
  last_ready_at: "2026-12-01T00:00:00Z",
  revision_count: 2,
  ready_count: 2,
  failed_count: 0,
  current_is_latest_ready: true,
  ...over
});

const rev = (over: Partial<CompileRow>): CompileRow => ({
  revision_id: "r-1",
  workspace_id: "w-demo",
  git_sha: "aaaaaaaaaaaaaaaa",
  branch: "main",
  status: "ready",
  kind: "main",
  owner_user_id: null,
  compiler_version: "1",
  schema_version: 1,
  started_at: "2026-12-01T00:00:00Z",
  finished_at: null,
  duration_ms: 5,
  file_count_seen: 1,
  file_count_compiled: 1,
  file_count_failed: 0,
  is_current_for_workspace: true,
  ...over
});

const rows = [
  ws({}),
  ws({
    workspace_id: "w-globex",
    workspace_name: "Globex",
    org_name: "Globex Corp",
    latest_status: "failed"
  })
];
const history = [
  rev({}),
  rev({
    revision_id: "r-2",
    git_sha: "bbbbbbbbbbbbbbbb",
    status: "failed",
    is_current_for_workspace: false
  })
];

const ok = <T,>(data: T) => ({ data, isPending: false, isError: false, isFetching: false });
const historyFails = { current: false };

// The panes that fetch on their own are not what this test is about: it checks which
// tiers exist, what each row says, and what selecting does to the URL.
vi.mock("@/hooks/api/compiles", () => ({
  useWorkspaceRevisions: (id: string) =>
    historyFails.current
      ? { data: undefined, isPending: false, isError: true, error: new Error("boom") }
      : ok({ items: id ? history : [], next: null, total: null })
}));
vi.mock("./components/CompileRevisionDetail", () => ({
  CompileRevisionDetail: ({ revisionId }: { revisionId: string }) => (
    <div data-testid='revision'>{revisionId}</div>
  )
}));
vi.mock("./components/CompilesOverview", () => ({
  CompilesOverview: () => <div data-testid='overview' />
}));
vi.mock("./components/CompileWorkspaceDetail", () => ({
  CompileWorkspaceDetail: ({ row }: { row: WorkspaceCompileRow }) => (
    <div data-testid='workspace'>{row.workspace_id}</div>
  )
}));

const Harness = () => {
  const selection = useCompilesSelection();
  const { search } = useLocation();
  return (
    <>
      <CompilesBrowser
        selection={selection}
        workspaces={ok({ rows, total_returned: rows.length })}
        revisions={ok({ items: [], next: null, total: null })}
        paused
      />
      <output data-testid='search'>{search}</output>
    </>
  );
};

const renderAt = (url: string) =>
  render(
    <MemoryRouter initialEntries={[url]}>
      <Routes>
        <Route path='/admin/compiles' element={<Harness />} />
      </Routes>
    </MemoryRouter>
  );

const column = (id: string) => screen.queryByTestId(`admin-compiles-browser-column-${id}`);

describe("CompilesBrowser", () => {
  afterEach(cleanup);

  it("opens on the overview, workspaces alphabetical, the failing one toned", () => {
    renderAt("/admin/compiles");
    expect(screen.getByTestId("overview")).toBeTruthy();
    expect(column("revisions")).toBeNull();
    const ids = within(column("workspaces") as HTMLElement)
      .getAllByRole("option")
      .map((o) => o.getAttribute("data-row-id"));
    expect(ids).toEqual(["__all__", "w-demo", "w-globex"]);
    expect(within(column("workspaces") as HTMLElement).getByText("failing")).toBeTruthy();
  });

  it("a workspace opens its revisions and its pane, keeping the search", () => {
    renderAt("/admin/compiles?q=a");
    fireEvent.click(screen.getByTestId("admin-compiles-browser-row-workspaces-w-demo"));
    expect(screen.getByTestId("search").textContent).toBe("?q=a&ws=w-demo");
    expect(screen.getByTestId("workspace").textContent).toBe("w-demo");
    const revisions = within(column("revisions") as HTMLElement);
    expect(revisions.getByText("current")).toBeTruthy();
    expect(revisions.getByText("failed")).toBeTruthy();
  });

  it("a revision opens its detail, and the path bar names its commit", () => {
    renderAt("/admin/compiles?ws=w-demo");
    fireEvent.click(screen.getByTestId("admin-compiles-browser-row-revisions-r-2"));
    expect(screen.getByTestId("search").textContent).toBe("?ws=w-demo&rev=r-2");
    expect(screen.getByTestId("revision").textContent).toBe("r-2");
    expect(screen.getByTestId("admin-compiles-browser-path").textContent).toContain("bbbbbbbbbbbb");
  });

  it("another workspace drops the revision rather than carrying it over", () => {
    renderAt("/admin/compiles?ws=w-demo&rev=r-2");
    fireEvent.click(screen.getByTestId("admin-compiles-browser-row-workspaces-w-globex"));
    expect(screen.getByTestId("search").textContent).toBe("?ws=w-globex");
  });

  // Below `lg` the Revisions column is hidden (CSS jsdom does not apply), and the overview
  // row no longer expands, so the workspace pane must reach each revision itself.
  it("lists a workspace's revisions in the pane, for widths without the rail", () => {
    renderAt("/admin/compiles?ws=w-demo");
    const links = within(screen.getByTestId("admin-compiles-revisions-fallback"))
      .getAllByRole("link")
      .map((a) => a.getAttribute("href"));
    expect(links).toEqual([
      "/admin/compiles?ws=w-demo&rev=r-1",
      "/admin/compiles?ws=w-demo&rev=r-2"
    ]);
  });

  it("a failed history read says so in the pane, not 'Loading revisions' forever", () => {
    historyFails.current = true;
    try {
      renderAt("/admin/compiles?ws=w-demo");
      expect(screen.queryByTestId("admin-compiles-revisions-fallback")).toBeNull();
      expect(screen.queryByText(/Loading revisions/)).toBeNull();
      expect(screen.getAllByTestId("admin-async-error").length).toBeGreaterThan(0);
    } finally {
      historyFails.current = false;
    }
  });

  it("still opens a workspace the list does not hold, and says why it has no summary", () => {
    renderAt("/admin/compiles?ws=w-hidden");
    expect(screen.getByTestId("admin-compiles-workspace-unlisted")).toBeTruthy();
    expect(column("revisions")).not.toBeNull();
  });
});
