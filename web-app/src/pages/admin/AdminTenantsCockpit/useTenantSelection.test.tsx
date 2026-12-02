// @vitest-environment jsdom
//
// What selecting does to the URL: an org keeps its page and drops its item, a key press
// replaces history where a click pushes it, and switching lists starts the new one clean.

import { act, renderHook } from "@testing-library/react";
import type { ReactNode } from "react";
import { MemoryRouter, useLocation, useNavigationType } from "react-router-dom";
import { describe, expect, it } from "vitest";
import { useTenantSelection } from "./useTenantSelection";

const at = (url: string) => ({
  wrapper: ({ children }: { children: ReactNode }) => (
    <MemoryRouter initialEntries={[url]}>{children}</MemoryRouter>
  )
});

const useProbe = () => ({
  selection: useTenantSelection(),
  search: useLocation().search,
  nav: useNavigationType()
});

describe("useTenantSelection", () => {
  it("keeps the page and drops the item when another org is chosen", () => {
    const { result } = renderHook(useProbe, at("/?type=orgs&id=o1&page=workspaces&item=w1"));
    act(() => result.current.selection.selectEntity("o2", "pointer"));
    expect(result.current.selection).toMatchObject({ id: "o2", page: "workspaces", item: null });
  });

  it("clears the page with the org", () => {
    const { result } = renderHook(useProbe, at("/?type=orgs&id=o1&page=compiles"));
    act(() => result.current.selection.selectEntity(null, "pointer"));
    expect(result.current.search).toBe("?type=orgs");
  });

  it("pushes a click and replaces a key press", () => {
    const { result } = renderHook(useProbe, at("/?type=orgs&id=o1"));
    act(() => result.current.selection.selectPage("members", "pointer"));
    expect(result.current.nav).toBe("PUSH");
    act(() => result.current.selection.selectPage("activity", "key"));
    expect(result.current.nav).toBe("REPLACE");
  });

  it("turns an old ?section= into the page on the next move", () => {
    const { result } = renderHook(useProbe, at("/?type=orgs&id=o1&section=oltp"));
    expect(result.current.selection.page).toBe("oltp");
    act(() => result.current.selection.selectItem("__all__", "key"));
    expect(result.current.search).not.toContain("section");
  });

  it("drops a workspace's own tab when the item changes", () => {
    const { result } = renderHook(
      useProbe,
      at("/?type=orgs&id=o1&page=workspaces&item=w1&tab=health")
    );
    act(() => result.current.selection.selectItem("w2", "key"));
    expect(result.current.search).toBe("?type=orgs&id=o1&page=workspaces&item=w2");
  });

  it("starts the new list clean when the type changes", () => {
    const { result } = renderHook(
      useProbe,
      at("/?type=orgs&id=o1&page=members&q=glo&filter=managed&partner=p1")
    );
    act(() => result.current.selection.setType("users"));
    expect(result.current.search).toBe("?type=users");
  });
});
