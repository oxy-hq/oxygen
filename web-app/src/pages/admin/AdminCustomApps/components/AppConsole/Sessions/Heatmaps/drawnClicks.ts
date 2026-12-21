import type { Heatmap, HeatmapElement } from "@/services/api/appHeatmaps";

/**
 * What a click map leaves out. The map is drawn over one region (the screen's busiest
 * scroller), because a region's coordinates and the document's do not mix, so clicks in
 * other regions and on fixed bars are counted here rather than dropped without a word.
 */
export type Undrawn = {
  /** Clicks the map holds. */
  drawn: number;
  /** Clicks on the screen. */
  total: number;
  /** Clicks in another region than the drawn one. */
  otherRegions: number;
  /** Clicks on `position: fixed` elements (`@viewport`), which have no place on a page. */
  fixed: number;
  /** The other regions clicked in, busiest first, each with its clicks. */
  regions: { name: string; clicks: number }[];
};

/** The clicks a map leaves out, or `null` when it holds them all or the server does not say. */
export function undrawnOf(
  heatmap: Pick<Heatmap, "totalClicks" | "drawnClicks" | "viewportClicks" | "regions" | "scroller">
): Undrawn | null {
  const { totalClicks: total, drawnClicks: drawn } = heatmap;
  if (total === undefined || drawn === undefined || drawn >= total) return null;
  const fixed = Math.min(heatmap.viewportClicks ?? 0, total - drawn);
  const drawnOn = heatmap.scroller ?? "";
  return {
    drawn,
    total,
    fixed,
    otherRegions: total - drawn - fixed,
    regions: (heatmap.regions ?? [])
      .filter((r) => r.scroller !== drawnOn && r.clicks > 0)
      .map((r) => ({ name: r.scroller || "the page", clicks: r.clicks }))
  };
}

const clicks = (n: number) => `${n.toLocaleString()} ${n === 1 ? "click" : "clicks"}`;

/** "Showing 478 of 635 clicks: 94 in other regions, 63 on fixed bars." */
export function undrawnSentence(u: Undrawn): string {
  const where = [
    u.otherRegions > 0 ? `${u.otherRegions.toLocaleString()} in other regions` : null,
    u.fixed > 0 ? `${u.fixed.toLocaleString()} on fixed bars` : null
  ].filter(Boolean);
  const head = `Showing ${u.drawn.toLocaleString()} of ${clicks(u.total)}`;
  return where.length > 0 ? `${head}: ${where.join(", ")}.` : `${head}.`;
}

/**
 * Why a screen with clicks has no map at all: every click was on a fixed bar (a PIN
 * pad, a full-screen dialog), which has no place on a page, so the server has no
 * recording to draw one from.
 */
export function nothingDrawnSentence(u: Undrawn): string {
  if (u.fixed < u.total) return undrawnSentence(u);
  return u.total === 1
    ? "The 1 click on this screen was on a fixed bar, which has no place on a page."
    : `All ${clicks(u.total)} on this screen were on fixed bars, which have no place on a page.`;
}

/** Of an element's clicks, how many are not on the map; `null` when the server does not say. */
export const undrawnClicksOf = (e: HeatmapElement): number | null =>
  e.drawnClicks === undefined ? null : Math.max(0, e.clicks - e.drawnClicks);
