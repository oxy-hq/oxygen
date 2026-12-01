// @vitest-environment jsdom

import { renderHook } from "@testing-library/react";
import type { ReactNode } from "react";
import { MemoryRouter } from "react-router-dom";
import { describe, expect, it, vi } from "vitest";
import type { CustomAppSummary } from "@/types/apps";
import { useRailGroups } from "./useShellNav";

vi.mock("@/stores/useCurrentOrg", () => ({
  default: <T,>(selector: (s: { org: { id: string; slug: string; name: string } }) => T) =>
    selector({ org: { id: "org-acme", slug: "acme", name: "Acme" } })
}));

const card = (id: string, name: string, builtIn = false): CustomAppSummary => ({
  id,
  slug: id,
  name,
  org_slug: "acme",
  url: `/customer-apps/acme/${id}/`,
  published_at: "2026-07-30T00:00:00Z",
  visibility: "org",
  built_in: builtIn
});

const wrapper = ({ children }: { children: ReactNode }) => (
  <MemoryRouter initialEntries={["/acme/home"]}>{children}</MemoryRouter>
);

describe("useRailGroups", () => {
  it("lists built-in apps right after Home, then the org's own apps", () => {
    const { result } = renderHook(
      () =>
        useRailGroups([
          card("ops", "Store ops"),
          card("people", "People", true),
          card("chat", "Chat", true)
        ]),
      { wrapper }
    );
    const keys = result.current.map((group) => group.map((item) => item.label));
    expect(keys).toEqual([["Home", "Chat", "People"], ["Store ops"]]);
  });

  it("keeps Home alone in its group with no built-ins", () => {
    const { result } = renderHook(() => useRailGroups([card("ops", "Store ops")]), { wrapper });
    expect(result.current.map((group) => group.map((item) => item.label))).toEqual([
      ["Home"],
      ["Store ops"]
    ]);
  });
});
