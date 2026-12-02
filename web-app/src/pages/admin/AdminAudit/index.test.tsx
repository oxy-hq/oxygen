// @vitest-environment jsdom

import { act, cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { AuditEvent, AuditSearchParams } from "@/types/audit";
import { plainEvent, TOKEN_ID, tokenEvent } from "./auditFixtures";

vi.setConfig({ testTimeout: 20000 });

const useAuditSearch = vi.fn();
vi.mock("@/hooks/api/audit", () => ({
  useAuditSearch: (params: AuditSearchParams) => useAuditSearch(params)
}));

import AdminAudit from "./index";

const show = (events: AuditEvent[], search = "", hasMore = false) => {
  useAuditSearch.mockReturnValue({
    data: { events, hasMore },
    isPending: false,
    isError: false,
    error: null,
    refetch: vi.fn()
  });
  render(
    <MemoryRouter initialEntries={[`/admin/audit${search}`]}>
      <AdminAudit />
    </MemoryRouter>
  );
  return userEvent.setup();
};

/** What the page last asked the server for. */
const asked = (): AuditSearchParams => useAuditSearch.mock.calls.at(-1)?.[0];

afterEach(() => {
  cleanup();
  useAuditSearch.mockReset();
});

describe("Admin → Audit, narrowed to one token", () => {
  it("asks for every token when the link names none", () => {
    show([plainEvent()]);
    expect(asked().token_id).toBeUndefined();
    expect(screen.queryByTestId("admin-audit-token-filter")).not.toBeInTheDocument();
    // Nothing is filtered, so there is nothing to clear.
    expect(screen.queryByRole("button", { name: "Clear" })).not.toBeInTheDocument();
  });

  it("narrows to the token a link names, and says which by its name", () => {
    show([tokenEvent()], `?token_id=${TOKEN_ID}`);
    expect(asked().token_id).toBe(TOKEN_ID);
    expect(screen.getByTestId("admin-audit-token-filter")).toHaveTextContent("Tokenlive check");
  });

  it("shows the start of the id while no loaded row names the token", () => {
    show([plainEvent()], `?token_id=${TOKEN_ID}`);
    expect(screen.getByTestId("admin-audit-token-filter")).toHaveTextContent("Token0b5c1d6e");
    // The whole id is a hover away.
    expect(screen.getByTestId("admin-audit-token-filter")).toHaveAttribute("title", TOKEN_ID);
  });

  it("reads a token_id that is not a UUID as no filter", () => {
    show([plainEvent()], "?token_id=refunds");
    expect(asked().token_id).toBeUndefined();
    expect(screen.queryByTestId("admin-audit-token-filter")).not.toBeInTheDocument();
  });

  it("narrows from a row's detail, then widens again from the chip", async () => {
    const user = show([tokenEvent()]);
    await user.click(screen.getByTestId("admin-audit-toggle"));
    await user.click(await screen.findByTestId("admin-audit-filter-token"));
    // The filter is set through the router: let its update land before reading it back.
    await act(async () => {});

    expect(asked().token_id).toBe(TOKEN_ID);
    expect(screen.getByTestId("admin-audit-token-filter")).toHaveTextContent("live check");
    // The row is now one of the token's own, so it no longer offers to narrow to it.
    expect(screen.queryByTestId("admin-audit-filter-token")).not.toBeInTheDocument();

    await user.click(screen.getByTestId("admin-audit-token-filter-clear"));
    await act(async () => {});
    expect(asked().token_id).toBeUndefined();
    expect(screen.queryByTestId("admin-audit-token-filter")).not.toBeInTheDocument();
  });

  it("drops the token with every other filter on Clear", async () => {
    const user = show([tokenEvent()], `?token_id=${TOKEN_ID}`);
    await user.click(screen.getByRole("button", { name: "Clear" }));
    await act(async () => {});
    expect(asked().token_id).toBeUndefined();
    expect(screen.queryByTestId("admin-audit-token-filter")).not.toBeInTheDocument();
  });

  it("keeps the other filters in the request beside the token", () => {
    show([tokenEvent()], `?token_id=${TOKEN_ID}`);
    expect(asked()).toEqual({
      q: undefined,
      action: undefined,
      outcome: undefined,
      token_id: TOKEN_ID,
      exclude_system: true,
      since: undefined,
      until: undefined,
      limit: 100,
      offset: 0
    });
  });
});

describe("Admin → Audit, people first and paged", () => {
  it("hides system actors until the switch shows them, and keeps that in the URL", async () => {
    const user = show([plainEvent()]);
    expect(asked().exclude_system).toBe(true);
    await user.click(screen.getByTestId("admin-audit-system"));
    await act(async () => {});
    expect(asked().exclude_system).toBeUndefined();
  });

  it("reads ?system=1 as showing them", () => {
    show([plainEvent()], "?system=1");
    expect(asked().exclude_system).toBeUndefined();
    expect(screen.getByTestId("admin-audit-system")).toBeChecked();
  });

  it("pages older through the URL and back to newer", async () => {
    const user = show([plainEvent()], "", true);
    expect(screen.getByTestId("admin-audit-pager-newer")).toBeDisabled();
    await user.click(screen.getByTestId("admin-audit-pager-older"));
    await act(async () => {});
    expect(asked().offset).toBe(100);
    expect(screen.getByTestId("admin-audit-pager-range")).toHaveTextContent("Events 101–101");
    await user.click(screen.getByTestId("admin-audit-pager-newer"));
    await act(async () => {});
    expect(asked().offset).toBe(0);
  });

  it("offers no pager when the first page is the whole log", () => {
    show([plainEvent()]);
    expect(screen.queryByTestId("admin-audit-pager")).not.toBeInTheDocument();
  });

  it("starts again at the newest page when a row narrows the log to its token, and back", async () => {
    const user = show([tokenEvent()], "?page=4", true);
    expect(asked().offset).toBe(300);
    await user.click(screen.getByTestId("admin-audit-toggle"));
    await user.click(await screen.findByTestId("admin-audit-filter-token"));
    await act(async () => {});
    expect(asked()).toMatchObject({ token_id: TOKEN_ID, offset: 0 });

    await user.click(screen.getByTestId("admin-audit-pager-older"));
    await act(async () => {});
    expect(asked().offset).toBe(100);
    await user.click(screen.getByTestId("admin-audit-token-filter-clear"));
    await act(async () => {});
    expect(asked()).toMatchObject({ token_id: undefined, offset: 0 });
  });

  it("starts again at the newest page when the date range changes", () => {
    show([plainEvent()], "?page=3&since=2026-11-01");
    expect(asked().offset).toBe(200);
    expect(asked().since).toBe(new Date(2026, 10, 1).toISOString());
  });
});
