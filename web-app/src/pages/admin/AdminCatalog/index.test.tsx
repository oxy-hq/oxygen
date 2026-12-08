// @vitest-environment jsdom

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CatalogEntry } from "@/services/api/catalog";

/**
 * The staff Catalog page (internal-docs/catalog-apps.md §2.6): each built-in app,
 * its installs and their stores, and the switches that install it.
 */

const api = vi.hoisted(() => ({
  list: vi.fn(),
  setDefault: vi.fn(),
  install: vi.fn(),
  refresh: vi.fn(),
  retire: vi.fn(),
  provision: vi.fn()
}));

vi.mock("@/services/api/catalog", () => ({
  CatalogService: {
    list: api.list,
    setDefault: api.setDefault,
    install: api.install,
    refresh: api.refresh,
    retire: api.retire
  }
}));
vi.mock("@/services/api/oltp", () => ({ AdminOltpService: { provision: api.provision } }));
vi.mock("@/hooks/api/featureFlags", () => ({
  useAdminOrgOptions: () => ({ orgs: [{ id: "org-c", name: "Cafe" }], isLoading: false })
}));

import AdminCatalog from "./index";

const people: CatalogEntry = {
  app_id: "app-people",
  slug: "people",
  name: "People",
  publisher_org_slug: "oxy",
  is_default: false,
  writer: "app:cat__apppeople",
  installs: [
    {
      install_id: "i-acme",
      org_id: "org-a",
      org_slug: "acme",
      slug: "people",
      store: "ready",
      pinned_build_id: null,
      last_error: null
    },
    {
      install_id: "i-poke",
      org_id: "org-p",
      org_slug: "poke",
      slug: "people",
      store: "needs_store",
      pinned_build_id: null,
      last_error: null
    },
    {
      install_id: "i-bad",
      org_id: "org-b",
      org_slug: "broken",
      slug: "people-app",
      store: "failed",
      pinned_build_id: "build-1",
      last_error: "0002_tags.sql: relation tags already exists"
    }
  ],
  not_installed: []
};

const renderPage = (url = "/admin/catalog") =>
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <MemoryRouter initialEntries={[url]}>
        <AdminCatalog />
      </MemoryRouter>
    </QueryClientProvider>
  );

beforeEach(() => {
  for (const fn of Object.values(api)) fn.mockReset();
  api.list.mockResolvedValue([people]);
});
afterEach(cleanup);

describe("AdminCatalog", () => {
  it("shows each install with its state", async () => {
    renderPage();
    const row = (slug: string) => screen.findByTestId(`catalog-install-${slug}`);
    expect(within(await row("acme")).getByText("Ready")).toBeTruthy();
    expect(within(await row("poke")).getByText("Needs store")).toBeTruthy();
    const broken = await row("broken");
    expect(within(broken).getByText("Migration failed")).toBeTruthy();
    expect(within(broken).getByText(/relation tags already exists/)).toBeTruthy();
  });

  it("provisions with the app's writer, then refreshes", async () => {
    api.provision.mockResolvedValue({});
    api.refresh.mockResolvedValue({ ...people.installs[1], store: "ready" });
    renderPage();
    const row = await screen.findByTestId("catalog-install-poke");
    fireEvent.click(within(row).getByRole("button", { name: "Provision" }));
    await waitFor(() => expect(api.refresh).toHaveBeenCalledWith("app-people", "i-poke"));
    expect(api.provision).toHaveBeenCalledWith("org-p", ["app:cat__apppeople"]);
  });

  it("asks before retiring, naming the install count", async () => {
    api.retire.mockResolvedValue(undefined);
    renderPage();
    // Retire is behind the app's menu, not beside Install.
    expect(screen.queryByRole("button", { name: "Retire" })).toBeNull();
    await userEvent.click(await screen.findByRole("button", { name: "More actions for People" }));
    await userEvent.click(await screen.findByRole("menuitem", { name: "Retire…" }));
    expect(within(await screen.findByRole("alertdialog")).getByText(/3 orgs/)).toBeTruthy();
    expect(api.retire).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Retire everywhere" }));
    await waitFor(() => expect(api.retire).toHaveBeenCalledWith("app-people"));
  });

  it("asks before installing everywhere, then sends the default flag", async () => {
    api.setDefault.mockResolvedValue({ ...people, is_default: true });
    renderPage();
    fireEvent.click(await screen.findByRole("button", { name: "Turn on…" }));
    expect(await screen.findByText(/every org that does not have it yet/)).toBeTruthy();
    expect(api.setDefault).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Turn on" }));
    await waitFor(() => expect(api.setDefault).toHaveBeenCalledWith("app-people", true));
  });

  it("leads with what needs a fix, each with its own button", async () => {
    renderPage();
    const attention = await screen.findByTestId("admin-catalog-attention");
    expect(within(attention).getByTestId("admin-catalog-attention-people-poke")).toBeTruthy();
    expect(within(attention).getByTestId("admin-catalog-attention-people-broken")).toBeTruthy();
    // A ready install is not on the list.
    expect(within(attention).queryByTestId("admin-catalog-attention-people-acme")).toBeNull();
    expect(within(attention).getByRole("button", { name: "Provision" })).toBeTruthy();
    expect(within(attention).getByRole("button", { name: "Retry" })).toBeTruthy();
  });

  it("lists an app's installs worst first", async () => {
    renderPage();
    const list = await screen.findByTestId("catalog-installs-people");
    const orgs = within(list)
      .getAllByTestId(/^catalog-install-[a-z]+$/)
      .map((el) => el.dataset.testid);
    expect(orgs).toEqual([
      "catalog-install-broken",
      "catalog-install-poke",
      "catalog-install-acme"
    ]);
  });

  it("opens the install a pasted link names, with its whole error", async () => {
    renderPage("/admin/catalog?app=app-people&install=i-bad");
    const detail = await screen.findByTestId("admin-catalog-install-detail");
    expect(within(detail).getByText("broken")).toBeTruthy();
    expect(
      within(screen.getByTestId("admin-catalog-install-detail-error")).getByText(
        "0002_tags.sql: relation tags already exists"
      )
    ).toBeTruthy();
    // The overview's cards are not on screen: the pane shows one thing.
    expect(screen.queryByTestId("admin-catalog-overview")).toBeNull();
  });

  it("says a stale install link is stale instead of falling back to the overview", async () => {
    renderPage("/admin/catalog?app=app-people&install=i-gone");
    expect(await screen.findByTestId("admin-catalog-missing-install")).toBeTruthy();
  });
});
