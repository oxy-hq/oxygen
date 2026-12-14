import { appSlugPath } from "./appReplays";
import { apiClient } from "./axios";
import { environmentParams } from "./customApps";

/**
 * Click and scroll heatmaps of a custom app, read from its session recordings
 * (`crates/custom-apps/api-serve/src/replay/heatmap.rs`). Same gate and the same 501 as the
 * recordings: an app that does not record sessions has no heatmap.
 */

/** Viewport-width bands: phone < 600 px, tablet 600–1199, desk ≥ 1200. */
export type HeatmapDevice = "any" | "phone" | "tablet" | "desk";

export interface HeatmapQuery {
  device: HeatmapDevice;
  hours: number;
  environment: string;
}

/** A screen people clicked on, with the base path stripped. */
export interface HeatmapScreen {
  path: string;
  clicks: number;
  sessions: number;
}

/** One cell of the click grid: `x` is a column across the document's width, `y` a row down it. */
export interface HeatmapCell {
  x: number;
  y: number;
  count: number;
}

export interface HeatmapElement {
  /** A descriptor such as `div.card>button#save`, never the element's text. */
  element: string;
  clicks: number;
  sessions: number;
}

export interface Heatmap {
  path: string;
  /** Columns across the document's width (100). */
  columns: number;
  /** CSS pixels per row down the document (16). */
  rowPx: number;
  /** The busiest cells. */
  cells: HeatmapCell[];
  elements: HeatmapElement[];
  /** Visits that reported how far down they scrolled. */
  scrollReports: number;
  /** `scrollReach[i]`: the share (0..1) of visits that got past (i + 1) × 10 % of the page. */
  scrollReach: number[];
  /**
   * Where the cells are placed. Empty for the document. Otherwise a CSS selector (names
   * escaped) of the region that scrolls, such as `main.oxy-shell__main`: `x` is then
   * across that region's `scrollWidth` and `y` down its scrolled content, from its top.
   * Absent from a server older than the change that added it, which means the document.
   */
  scroller?: string;
  /** A recent recording of the screen and the moment of a click in it: what to draw the page from. */
  sample: { recordingId: string; atMs: number } | null;
}

export const AppHeatmapsService = {
  async screens(orgSlug: string, appSlug: string, query: HeatmapQuery): Promise<HeatmapScreen[]> {
    const response = await apiClient.get<{ screens: HeatmapScreen[] }>(
      `${appSlugPath(orgSlug, appSlug)}/heatmap/screens`,
      {
        params: {
          device: query.device,
          hours: query.hours,
          ...environmentParams(query.environment)
        }
      }
    );
    return response.data.screens;
  },

  async heatmap(
    orgSlug: string,
    appSlug: string,
    path: string,
    query: HeatmapQuery
  ): Promise<Heatmap> {
    const response = await apiClient.get<Heatmap>(`${appSlugPath(orgSlug, appSlug)}/heatmap`, {
      params: {
        path,
        device: query.device,
        hours: query.hours,
        ...environmentParams(query.environment)
      }
    });
    return response.data;
  }
};
