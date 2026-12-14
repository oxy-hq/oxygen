// @vitest-environment jsdom
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { useEffect, useState } from "react";
import { MemoryRouter } from "react-router-dom";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Heatmap } from "@/services/api/appHeatmaps";
import { AppReplaysService } from "@/services/api/appReplays";
import type { CustomApp } from "@/types/apps";
import type { HeatPlacement } from "./HeatmapStage";

vi.mock("@/services/api/appReplays", () => ({ AppReplaysService: { get: vi.fn() } }));
// The stage needs a real browser to place anything; here it only reports where it laid
// the layer, which is what the page words.
const placed = vi.hoisted(() => ({ placement: "region" as HeatPlacement, outside: 0 }));
vi.mock("./HeatmapStage", () => ({
  HeatmapStage: ({ onPlaced }: { onPlaced?: (p: typeof placed) => void }) => {
    const [reported, setReported] = useState(false);
    useEffect(() => {
      onPlaced?.({ ...placed });
      setReported(true);
    }, [onPlaced]);
    return <div data-testid='admin-app-heatmap-stage' data-reported={reported ? "yes" : "no"} />;
  }
}));

import { recording, summary } from "../__tests__/fakeRrweb";
import { HeatmapPage } from "./HeatmapPage";

const app = { id: "app-1", name: "Ops", org_slug: "acme", slug: "ops" } as CustomApp;
const heatmap: Heatmap = {
  path: "/checklists",
  columns: 100,
  rowPx: 16,
  cells: [],
  elements: [],
  scrollReports: 0,
  scrollReach: [],
  scroller: "div.oxy-shell > div.oxy-shell__content-col > main.oxy-shell__main",
  sample: { recordingId: "rec-1", atMs: 3000 }
};

const renderPage = () =>
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <MemoryRouter>
        <HeatmapPage app={app} environment='production' heatmap={heatmap} />
      </MemoryRouter>
    </QueryClientProvider>
  );

/** The page as it stands once the stage has said where it laid the layer. */
const settled = async () => {
  const stage = await screen.findByTestId("admin-app-heatmap-stage");
  await waitFor(() => expect(stage.getAttribute("data-reported")).toBe("yes"));
};

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("HeatmapPage", () => {
  it("says it fell back to the whole page when the scrolling region is gone", async () => {
    vi.mocked(AppReplaysService.get).mockResolvedValue(recording(summary()));
    placed.placement = "missing";
    renderPage();
    await settled();
    expect(screen.getByTestId("admin-app-heatmap-region-missing").textContent).toContain(
      "Drawn on the whole page: the scrolling region was not found in this recording."
    );
  });

  it("says nothing of the kind when the region was found, and names it for clicks past its end", async () => {
    vi.mocked(AppReplaysService.get).mockResolvedValue(recording(summary()));
    placed.placement = "region";
    placed.outside = 2;
    renderPage();
    await settled();
    expect(screen.getByTestId("admin-app-heatmap-drawn-from").textContent).toContain(
      "2 clicks were further down than this scrolling region reaches."
    );
    expect(screen.queryByTestId("admin-app-heatmap-region-missing")).toBeNull();
  });
});
