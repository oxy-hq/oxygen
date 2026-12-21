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

const renderPage = (over: Partial<Heatmap> = {}) =>
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <MemoryRouter>
        <HeatmapPage app={app} environment='production' heatmap={{ ...heatmap, ...over }} />
      </MemoryRouter>
    </QueryClientProvider>
  );

/** Production's phone map of `/`: 635 clicks, 478 in the shell's main region. */
const phoneCounts: Partial<Heatmap> = {
  totalClicks: 635,
  drawnClicks: 478,
  viewportClicks: 63,
  regions: [
    { scroller: heatmap.scroller ?? "", clicks: 478 },
    { scroller: "div.board", clicks: 94 }
  ]
};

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

  it("says how many of the screen's clicks the map leaves out, and where they were", async () => {
    vi.mocked(AppReplaysService.get).mockResolvedValue(recording(summary()));
    placed.placement = "region";
    placed.outside = 0;
    renderPage(phoneCounts);
    await settled();
    const left = screen.getByTestId("admin-app-heatmap-undrawn");
    expect(left.textContent).toBe(
      "Showing 478 of 635 clicks: 94 in other regions, 63 on fixed bars."
    );
    expect(left.getAttribute("title")).toContain("div.board: 94");
  });

  it("says a screen tapped only on fixed bars has nothing to draw, not that it has no recording", () => {
    // What the server sends for five taps on a fixed PIN pad: no region, so no sample.
    renderPage({
      scroller: "",
      sample: null,
      totalClicks: 5,
      drawnClicks: 0,
      viewportClicks: 5,
      regions: []
    });
    expect(screen.getByTestId("admin-app-heatmap-nothing-drawn")).toHaveTextContent(
      "All 5 clicks on this screen were on fixed bars, which have no place on a page."
    );
    expect(screen.queryByTestId("admin-app-heatmap-no-sample")).toBeNull();
    expect(AppReplaysService.get).not.toHaveBeenCalled();
  });

  it("says there is no recording to draw from only when the screen has no click", () => {
    renderPage({ sample: null, totalClicks: 0, drawnClicks: 0, viewportClicks: 0, regions: [] });
    expect(screen.getByTestId("admin-app-heatmap-no-sample")).toHaveTextContent(
      "No recording of this screen to draw it from."
    );
  });

  it("says nothing is left out when the map holds every click, or the server does not say", async () => {
    vi.mocked(AppReplaysService.get).mockResolvedValue(recording(summary()));
    placed.placement = "region";
    renderPage({ totalClicks: 478, drawnClicks: 478, viewportClicks: 0, regions: [] });
    await settled();
    expect(screen.queryByTestId("admin-app-heatmap-undrawn")).toBeNull();
    cleanup();
    renderPage();
    await settled();
    expect(screen.queryByTestId("admin-app-heatmap-undrawn")).toBeNull();
    // Positive control: the same page with clicks left out says so.
    cleanup();
    renderPage(phoneCounts);
    await settled();
    expect(screen.getByTestId("admin-app-heatmap-undrawn")).toBeInTheDocument();
  });
});
