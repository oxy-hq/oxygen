// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderHook, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import ROUTES from "@/libs/utils/routes";
import { usePrefetchAdminRoute } from "./usePrefetchAdminRoute";

const calls = vi.hoisted(() => ({ list: 0, orgs: 0, health: 0, catalog: 0 }));

vi.mock("@/services/api/customApps", () => ({
  CustomAppsService: {
    list: async () => {
      calls.list += 1;
      return { items: [], total: 0 };
    },
    listOrgs: async () => {
      calls.orgs += 1;
      return [];
    },
    fleetHealth: async () => {
      calls.health += 1;
      return { apps: [], evaluated_at: new Date(0).toISOString() };
    }
  }
}));
vi.mock("@/services/api/catalog", () => ({
  CatalogService: {
    list: async () => {
      calls.catalog += 1;
      return [];
    }
  }
}));
// The page chunks are not what this test is about, and loading them is slow.
vi.mock("@/pages/admin/AdminCustomApps", () => ({}));
vi.mock("@/pages/admin/AdminCatalog", () => ({}));

function setup() {
  const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={qc}>{children}</QueryClientProvider>
  );
  return renderHook(() => usePrefetchAdminRoute(), { wrapper }).result.current;
}

describe("usePrefetchAdminRoute", () => {
  beforeEach(() => {
    calls.list = calls.orgs = calls.health = calls.catalog = 0;
    vi.useFakeTimers({ shouldAdvanceTime: true, toFake: ["Date"] });
  });
  afterEach(() => vi.useRealTimers());

  // Review F1 on #5231: the page's own options keep staleTime 0, so every pass of the
  // pointer re-sent the registry's heaviest read.
  it("sends the registry read once for repeated hovers, and again once it has aged", async () => {
    const intent = setup()(ROUTES.ADMIN.CUSTOMER_APPS);
    expect(intent).toBeDefined();
    intent?.();
    await waitFor(() => expect(calls.list).toBe(1));
    expect(calls.orgs).toBe(1);

    intent?.();
    intent?.();
    await Promise.resolve();
    expect(calls.list).toBe(1);
    expect(calls.orgs).toBe(1);

    vi.setSystemTime(Date.now() + 31_000);
    intent?.();
    await waitFor(() => expect(calls.list).toBe(2));
  });

  it("does the same for the catalog", async () => {
    const intent = setup()(ROUTES.ADMIN.CATALOG);
    intent?.();
    await waitFor(() => expect(calls.catalog).toBe(1));
    intent?.();
    await Promise.resolve();
    expect(calls.catalog).toBe(1);
  });

  it("has nothing to warm for other entries", () => {
    expect(setup()("/admin/feature-flags")).toBeUndefined();
  });
});
