// @vitest-environment jsdom

import { renderHook } from "@testing-library/react";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it } from "vitest";
import useCurrentOrg from "@/stores/useCurrentOrg";
import type { Organization } from "@/types/organization";
import { usePageName } from "./usePageName";

const nameAt = (path: string) =>
  renderHook(() => usePageName(), {
    wrapper: ({ children }: { children: ReactNode }) => (
      <MemoryRouter initialEntries={[path]}>{children}</MemoryRouter>
    )
  }).result.current;

beforeEach(() => {
  useCurrentOrg.setState({ org: { id: "org-1", slug: "acme", name: "Acme" } as Organization });
});

describe("the breadcrumb's page name", () => {
  // Settings sits in the same shell as the home, so the bar must not call it "Home".
  it.each([
    "/acme/settings",
    "/acme/settings/organization/members/roles",
    "/settings/workspace/airhouse"
  ])("names %s Settings", (path) => {
    expect(nameAt(path)).toBe("Settings");
  });

  it("does not take a page whose name merely contains the word for settings", () => {
    expect(nameAt("/acme/home")).toBe("Home");
    expect(nameAt("/acme/settings-archive")).toBe("Home");
  });
});
