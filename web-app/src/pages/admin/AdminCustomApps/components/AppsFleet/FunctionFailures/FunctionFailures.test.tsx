// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { FunctionFailureGroup, FunctionFailureSummary } from "@/types/appPauses";
import { FunctionFailures } from ".";

type Read = {
  isPending: boolean;
  isError: boolean;
  data: FunctionFailureSummary | undefined;
  error?: unknown;
  refetch: () => void;
};
let read: Read;
const query = vi.fn();

vi.mock("@/hooks/api/customApps/useFunctionPauses", () => ({
  useFunctionFailures: (q: unknown) => {
    query(q);
    return read;
  }
}));

const NOW = Date.parse("2026-12-20T03:00:00Z");

const group = (over: Partial<FunctionFailureGroup> = {}): FunctionFailureGroup => ({
  org_id: "o1",
  org_slug: "acme",
  org_name: "Acme",
  app_id: "a1",
  app_slug: "books",
  app_name: "Books",
  function_name: "post-je",
  failures: 41,
  first_failed_at: "2026-12-20T00:00:00Z",
  last_failed_at: "2026-12-20T02:30:00Z",
  kinds: ["host_call", "timeout"],
  fingerprints: 2,
  sample_error: "ctx.warehouse: failed to convert query results",
  functions_paused: false,
  function_paused: false,
  ...over
});

const ok = (groups: FunctionFailureGroup[], over: Partial<FunctionFailureSummary> = {}) => {
  read = {
    isPending: false,
    isError: false,
    refetch: vi.fn(),
    data: {
      since: "2026-12-19T03:00:00Z",
      until: "2026-12-20T03:00:00Z",
      groups,
      total_failures: groups.reduce((n, g) => n + g.failures, 0),
      truncated: false,
      ...over
    }
  };
};

const panel = (scopeOrg: string | null = null) =>
  render(
    <MemoryRouter>
      <FunctionFailures scopeOrg={scopeOrg} orgId={scopeOrg ? "o1" : undefined} />
    </MemoryRouter>
  );

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(NOW);
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  query.mockReset();
});

describe("FunctionFailures", () => {
  it("leads with the number, then one line per function", () => {
    ok([group(), group({ app_id: "a2", app_slug: "pos", app_name: "POS", failures: 16 })]);
    panel();
    expect(screen.getByTestId("admin-apps-failures-lead").textContent).toBe(
      "57failures in 2 functions across 2 apps"
    );
    expect(screen.getByTestId("admin-apps-failure-a1:post-je-count").textContent).toBe(
      "41 failures"
    );
    expect(screen.getByTestId("admin-apps-failure-a1:post-je-kinds").textContent).toBe(
      "host_call, timeout"
    );
    expect(screen.getByTestId("admin-apps-failure-a1:post-je-last").textContent).toBe(
      "last 30m ago"
    );
  });

  it("draws the five worst and the rest on Show more", () => {
    ok(Array.from({ length: 7 }, (_, i) => group({ function_name: `fn-${i}`, failures: 70 - i })));
    panel();
    expect(screen.getAllByRole("listitem")).toHaveLength(5);
    expect(screen.queryByTestId("admin-apps-failure-a1:fn-5")).toBeNull();
    const more = screen.getByTestId("admin-apps-failures-more");
    expect(more.textContent).toBe("Show more (2 left)");
    fireEvent.click(more);
    expect(screen.getAllByRole("listitem")).toHaveLength(7);
    expect(screen.queryByTestId("admin-apps-failures-more")).toBeNull();
  });

  it("opens the app's Functions page on the function", () => {
    ok([group()]);
    panel();
    expect(screen.getByTestId("admin-apps-failure-a1:post-je-open").getAttribute("href")).toBe(
      "/admin/apps/acme/books/functions?fn=post-je"
    );
  });

  it("clamps the error to two lines and opens all of it on a click", () => {
    ok([group({ sample_error: "line one\nline two\nline three\nline four" })]);
    panel();
    const error = screen.getByTestId("admin-apps-failure-a1:post-je-error");
    expect(error.className).toContain("line-clamp-2");
    fireEvent.click(error);
    expect(error.className).not.toContain("line-clamp-2");
    expect(error.className).toContain("whitespace-pre-wrap");
    expect(error.textContent).toContain("line four");
  });

  it("names the org only when the fleet is not already one org's", () => {
    ok([group()]);
    const all = panel();
    expect(all.container.textContent).toContain("Acme");
    cleanup();
    ok([group()]);
    const one = panel("acme");
    expect(one.container.textContent).not.toContain("Acme");
  });

  it("marks a paused function, and a function of a paused app", () => {
    ok([
      group({ function_paused: true }),
      group({ app_id: "a2", app_slug: "pos", functions_paused: true })
    ]);
    panel();
    expect(
      screen.getByTestId("admin-apps-failure-a1:post-je-paused").getAttribute("data-paused-by")
    ).toBe("function");
    expect(
      screen.getByTestId("admin-apps-failure-a2:post-je-paused").getAttribute("data-paused-by")
    ).toBe("app");
  });

  it("says in one line when nothing failed, naming the window", () => {
    ok([]);
    panel();
    expect(screen.getByTestId("admin-apps-failures-empty").textContent).toBe(
      "No function failed in production in the last 24 hours."
    );
  });

  // The rule the admin kit exists for: a source that did not answer is not an empty one.
  it("shows a failed read as an error with a retry, never as the empty line", () => {
    read = {
      isPending: false,
      isError: true,
      data: undefined,
      error: new Error("function-failures: 500"),
      refetch: vi.fn()
    };
    panel();
    expect(screen.getByTestId("admin-async-error")).toBeTruthy();
    expect(screen.queryByTestId("admin-apps-failures-empty")).toBeNull();
    expect(screen.queryByTestId("admin-apps-failures-lead")).toBeNull();
  });

  it("says when the server cut the list", () => {
    ok([group()], { truncated: true, total_failures: 9000 });
    panel();
    expect(screen.getByTestId("admin-apps-failures-truncated")).toBeTruthy();
    expect(screen.getByTestId("admin-apps-failures-lead").textContent).toContain(
      "at least 1 function"
    );
  });

  it("reads 24 hours first and 7 days when asked, with the window in the request", () => {
    ok([]);
    panel();
    const first = query.mock.calls.at(-1)?.[0] as { since: string; until: string };
    expect(Date.parse(first.until) - Date.parse(first.since)).toBe(24 * 3_600_000);
    fireEvent.click(screen.getByTestId("admin-apps-failures-window-7d"));
    const next = query.mock.calls.at(-1)?.[0] as { since: string; until: string };
    expect(Date.parse(next.until) - Date.parse(next.since)).toBe(7 * 24 * 3_600_000);
    expect(screen.getByTestId("admin-apps-failures-empty").textContent).toContain("7 days");
  });

  it("narrows the request to the org by id when it knows it", () => {
    ok([]);
    panel("acme");
    expect(query.mock.calls.at(-1)?.[0]).toMatchObject({ orgId: "o1" });
  });
});
