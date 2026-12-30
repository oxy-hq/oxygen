// @vitest-environment jsdom
import { cleanup, render, screen, within } from "@testing-library/react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { LiveViewer } from "@/services/api/appReplays";

vi.mock("rrweb", async () => await import("../__tests__/fakeRrweb"));

import { LiveViewers } from "./index";

const viewer = (recordingId: string, idleSeconds: number | null): LiveViewer => ({
  recordingId,
  userId: `u-${recordingId}`,
  userEmail: `${recordingId}@acme.test`,
  startedAt: "2026-12-23T04:45:00Z",
  lastSeenAt: "2026-12-23T04:45:50Z",
  currentPath: "/checklists",
  viewportWidth: 390,
  idleSeconds
});

afterEach(cleanup);

const renderList = (viewers: LiveViewer[], onWatch = vi.fn()) =>
  render(
    <MemoryRouter>
      <LiveViewers viewers={viewers} watching={null} onWatch={onWatch} />
    </MemoryRouter>
  );

describe("LiveViewers", () => {
  it("lists idle people after the active ones, each saying how long", () => {
    renderList([viewer("reading", 240), viewer("tapping", null), viewer("away", 61)]);
    const rows = within(screen.getByTestId("admin-app-live-list"))
      .getAllByRole("row")
      .slice(1)
      .map((r) => r.getAttribute("data-testid"));
    expect(rows).toEqual([
      "admin-app-live-row-tapping",
      "admin-app-live-row-reading",
      "admin-app-live-row-away"
    ]);
    expect(screen.getByTestId("admin-app-live-now-tapping").textContent).toBe("Active");
    expect(screen.getByTestId("admin-app-live-now-reading").textContent).toBe("Idle 4 min");
    expect(screen.getByTestId("admin-app-live-now-away").textContent).toBe("Idle 1 min");
  });

  it("counts active people in the header and says the idle ones separately", () => {
    renderList([viewer("reading", 240), viewer("tapping", null), viewer("away", 61)]);
    expect(screen.getByTestId("admin-app-live-kpis-people-value").textContent).toBe("1");
    const people = screen.getByTestId("admin-app-live-kpis-people").textContent;
    expect(people).toContain("Active now");
    expect(people).toContain("1 person");
    expect(screen.getByTestId("admin-app-live-kpis-idle-value").textContent).toBe("2");
    expect(screen.getByTestId("admin-app-live-kpis-idle").textContent).toContain("2 people");
  });

  it("watches an idle person as it watches an active one", () => {
    const onWatch = vi.fn();
    renderList([viewer("reading", 240)], onWatch);
    screen.getByTestId("admin-app-live-watch-reading").click();
    expect(onWatch).toHaveBeenCalledWith(expect.objectContaining({ recordingId: "reading" }));
  });
});
