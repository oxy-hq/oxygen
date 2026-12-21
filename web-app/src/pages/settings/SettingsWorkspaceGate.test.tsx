// @vitest-environment jsdom
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import useCurrentWorkspace from "@/stores/useCurrentWorkspace";
import type { Workspace } from "@/types/workspace";
import SettingsWorkspaceGate from "./SettingsWorkspaceGate";

const WS = { id: "ws-1", name: "Acme Internal Analytics" } as unknown as Workspace;

vi.mock("@/components/useResolveOrgForGuard", () => ({
  useResolveOrgForGuard: () => ({ org: { id: "org-1", slug: "acme" }, isPending: false })
}));
const workspaceQuery = vi.hoisted(() => ({ failed: false }));
vi.mock("@/hooks/api/workspaces/useWorkspaces", () => ({
  useAllWorkspaces: () => ({ data: [WS], isPending: false }),
  useWorkspace: () =>
    workspaceQuery.failed ? { data: undefined, isError: true } : { data: WS, isError: false }
}));
vi.mock("@/hooks/useLandingWorkspace", () => ({
  useLandingWorkspace: () => ({ target: WS, isPending: false })
}));
vi.mock("@/hooks/useOauthConnectReturn", () => ({ default: () => {} }));

/** Records what the gate decided, instead of rendering the whole surface. */
const seen: boolean[] = [];
const pendingSeen: boolean[] = [];
vi.mock("./SettingsPage", () => ({
  default: ({ contextReady, navPending }: { contextReady?: boolean; navPending?: boolean }) => {
    seen.push(!!contextReady);
    pendingSeen.push(!!navPending);
    return (
      <>
        <output data-testid='ready'>{String(contextReady)}</output>
        <output data-testid='nav-pending'>{String(navPending)}</output>
      </>
    );
  }
}));

beforeEach(() => {
  seen.length = 0;
  pendingSeen.length = 0;
  workspaceQuery.failed = false;
  useCurrentWorkspace.setState({ workspace: null });
});
afterEach(cleanup);

const renderGate = () =>
  render(
    <MemoryRouter initialEntries={["/acme/settings/organization/members"]}>
      <Routes>
        <Route path=':orgSlug/settings/*' element={<SettingsWorkspaceGate />} />
      </Routes>
    </MemoryRouter>
  );

describe("SettingsWorkspaceGate", () => {
  it("is not ready until the workspace is in the store, not merely fetched", async () => {
    // The race this exists for: keyed on the query, readiness flipped true on the render the
    // fetch resolved — one commit before the effect writes the store. In that render the nav
    // still sees no workspace, so a Data section is not in it, and because child effects run
    // first the redirect fired before `setWorkspace`. Every cold load of a workspace-gated
    // address was bounced: refresh, a bookmark, a shared link, the OAuth return.
    render(
      <MemoryRouter initialEntries={["/acme/settings/workspace/oltp"]}>
        <Routes>
          <Route path=':orgSlug/settings/*' element={<SettingsWorkspaceGate />} />
        </Routes>
      </MemoryRouter>
    );

    // Whatever it reported first, it was not "ready" before the store was written.
    expect(seen[0]).toBe(false);

    await waitFor(() => expect(screen.getByTestId("ready").textContent).toBe("true"));
    expect(useCurrentWorkspace.getState().workspace?.id).toBe("ws-1");
  });

  it("stops promising more pages in the rail once the workspace has failed", () => {
    // The pages that need no workspace are already drawn; placeholders under them for pages
    // that are never coming would wait forever.
    workspaceQuery.failed = true;
    renderGate();
    expect(screen.getByTestId("ready").textContent).toBe("false");
    expect(screen.getByTestId("nav-pending").textContent).toBe("false");
  });

  it("promises more pages while the workspace is on its way, and none once it has landed", async () => {
    renderGate();
    expect(pendingSeen[0]).toBe(true);
    await waitFor(() => expect(screen.getByTestId("nav-pending").textContent).toBe("false"));
  });
});
