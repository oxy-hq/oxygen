// @vitest-environment jsdom

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import type { ExplorerRun, ExplorerThread } from "@/services/api/adminExplorer";
import type { AdminListPage, AdminListRequest } from "@/services/api/adminList";
import AdminExplorer from "./index";

// The one page fetcher every admin list goes through: a first page is
// `{ path, params }`, a later one the server's `rel="next"` URL.
const fetchPage = vi.fn<(request: AdminListRequest | string) => Promise<AdminListPage<unknown>>>();

vi.mock("@/services/api/adminList", async (importOriginal) => ({
  ...(await importOriginal<typeof import("@/services/api/adminList")>()),
  fetchAdminPage: (request: AdminListRequest | string) => fetchPage(request)
}));

/** Answer first pages by path; a `Link` follow by its URL. */
function serve(routes: {
  threads?: AdminListPage<ExplorerThread>;
  runs?: AdminListPage<ExplorerRun>;
  next?: Record<string, AdminListPage<unknown>>;
}) {
  fetchPage.mockImplementation(async (request) => {
    if (typeof request === "string") {
      const page = routes.next?.[request];
      if (!page) throw new Error(`unexpected link ${request}`);
      return page;
    }
    const page = request.path.endsWith("/threads") ? routes.threads : routes.runs;
    if (!page) throw new Error(`unexpected path ${request.path}`);
    return page;
  });
}

/** The params the last first-page request for `resource` carried. */
function lastParams(resource: "threads" | "runs"): Record<string, unknown> | undefined {
  const firsts = fetchPage.mock.calls
    .map(([request]) => request)
    .filter((r): r is AdminListRequest => typeof r !== "string" && r.path.endsWith(resource));
  return firsts.at(-1)?.params as Record<string, unknown> | undefined;
}

const THREAD: ExplorerThread = {
  id: "thread-1",
  title: "Why is the revenue dashboard showing negative numbers for EMEA?",
  input_snippet: "Can you check why the EMEA revenue chart is showing negative values?",
  source_type: "agent",
  is_processing: true,
  created_at: new Date(Date.now() - 5 * 60_000).toISOString(),
  user_email: "operator0@acme.io",
  workspace_id: "ws-1",
  workspace_name: "Acme Workspace 1",
  org_id: "org-1",
  org_name: "Acme Corp 1",
  org_slug: "acme-1"
};

const FAILED_RUN: ExplorerRun = {
  id: "run-1",
  question_snippet: "What was the week-over-week change in active users?",
  task_status: "failed",
  source_type: "analytics",
  error_message:
    "OxyError::Database: connection to warehouse timed out after 30s\n  at crates/agentic/connector/src/postgres.rs:142",
  created_at: new Date(Date.now() - 3 * 60_000).toISOString(),
  thread_id: "thread-1",
  workspace_id: "ws-1",
  workspace_name: "Acme Workspace 1",
  org_id: "org-1",
  org_name: "Acme Corp 1",
  org_slug: "acme-1",
  user_email: "operator0@acme.io"
};

const DONE_RUN: ExplorerRun = {
  ...FAILED_RUN,
  id: "run-2",
  task_status: "done",
  error_message: null,
  question_snippet: "How many active users last week?"
};

function page<T>(items: T[], total: number | null = items.length, next: string | null = null) {
  return { items, total, next } satisfies AdminListPage<T>;
}

function manyThreads(count: number, idOffset = 0): ExplorerThread[] {
  return Array.from({ length: count }, (_, i) => ({ ...THREAD, id: `thread-${idOffset + i}` }));
}

const wrap = (ui: ReactNode) => {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return (
    <MemoryRouter>
      <QueryClientProvider client={qc}>{ui}</QueryClientProvider>
    </MemoryRouter>
  );
};

beforeAll(() => {
  // jsdom doesn't implement these, but Radix Select needs them.
  window.HTMLElement.prototype.scrollIntoView = vi.fn();
  window.HTMLElement.prototype.hasPointerCapture = vi.fn();
  window.HTMLElement.prototype.releasePointerCapture = vi.fn();
});

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("AdminExplorer", () => {
  it("renders the threads table by default", async () => {
    serve({ threads: page([THREAD]) });
    render(wrap(<AdminExplorer />));

    expect(await screen.findByText(/Why is the revenue dashboard/)).toBeInTheDocument();
    expect(screen.getByText("Acme Workspace 1 · Acme Corp 1")).toBeInTheDocument();
    expect(screen.getByText("operator0@acme.io")).toBeInTheDocument();
    expect(screen.getByText("live")).toBeInTheDocument();
    expect(screen.getByText("1 result")).toBeInTheDocument();
  });

  it("switches to the runs tab and expands a failed row to show its error", async () => {
    serve({ threads: page([THREAD]), runs: page([FAILED_RUN, DONE_RUN]) });
    render(wrap(<AdminExplorer />));

    await screen.findByText(/Why is the revenue dashboard/);
    await userEvent.click(screen.getByRole("button", { name: "Runs" }));

    expect(await screen.findByText(/week-over-week change/)).toBeInTheDocument();
    expect(screen.getByText("failed")).toBeInTheDocument();
    expect(screen.getByText("done")).toBeInTheDocument();

    // error detail is collapsed until the row is clicked
    expect(screen.queryByText(/connection to warehouse timed out/)).not.toBeInTheDocument();

    await userEvent.click(screen.getByText(/week-over-week change in active users\?/));

    expect(await screen.findByText(/connection to warehouse timed out/)).toBeInTheDocument();
    expect(screen.getByRole("link", { name: /Open thread/ })).toBeInTheDocument();
  });

  it("debounces the search box into the first page's params", async () => {
    serve({ threads: page([THREAD]) });
    render(wrap(<AdminExplorer />));
    await screen.findByText(/Why is the revenue dashboard/);

    await userEvent.type(screen.getByLabelText("Search"), "EMEA");

    await waitFor(() => {
      expect(lastParams("threads")).toEqual(expect.objectContaining({ search: "EMEA" }));
    });
  });

  it("sends the status filter as a new first page", async () => {
    serve({ threads: page([THREAD]) });
    render(wrap(<AdminExplorer />));
    await screen.findByText(/Why is the revenue dashboard/);

    await userEvent.click(screen.getByLabelText("Status filter"));
    await userEvent.click(await screen.findByRole("option", { name: "Live" }));

    await waitFor(() => {
      expect(lastParams("threads")).toEqual(expect.objectContaining({ status: "live" }));
    });
    expect(lastParams("threads")).not.toHaveProperty("page");
  });

  it("states the server's count and loads the next page from its link", async () => {
    const next = "/api/admin/explorer/threads?page=2&page_size=25";
    serve({
      threads: page(manyThreads(25), 30, next),
      next: { [next]: page(manyThreads(5, 25), 30) }
    });
    render(wrap(<AdminExplorer />));
    await screen.findByText("30 results");
    expect(screen.getByTestId("admin-load-more-count")).toHaveTextContent("Showing 25 of 30");

    await userEvent.click(screen.getByTestId("admin-load-more-button"));

    await waitFor(() => {
      expect(fetchPage).toHaveBeenCalledWith(next);
    });
    // Every row is loaded: the foot goes away rather than offering nothing.
    await waitFor(() => {
      expect(screen.queryByTestId("admin-load-more")).not.toBeInTheDocument();
    });
  });
});
