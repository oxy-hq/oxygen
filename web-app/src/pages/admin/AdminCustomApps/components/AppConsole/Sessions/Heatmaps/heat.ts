/**
 * The click grid as a heat layer over a page: where each cell sits on the drawn
 * document, how hot it is, and how a canvas that size can be drawn without running
 * past what a browser will allocate. Pure, so the arithmetic is tested.
 *
 * The grid is the server's (`replay_heatmap.rs`): a cell's `x` is a column, one of
 * `columns` across the document's width (a share of it, so a 1280 and a 1440 desk line
 * up), and `y` is a row of `rowPx` CSS pixels down it.
 */

export type GridCell = { x: number; y: number; count: number };

/** One spot to paint, in document pixels. `weight` is 0..1 of the busiest cell. */
export type HeatSpot = { x: number; y: number; weight: number };

/** A spot's alpha runs from faint (one click among many) to strong, never opaque. */
export const MIN_ALPHA = 0.15;
export const MAX_ALPHA = 0.7;
/** Above this weight a spot is drawn in the hot tone, below it in the warm one. */
export const HOT_WEIGHT = 0.5;

/**
 * Where each cell lands on a document `docWidth` × `docHeight`, weighted by the busiest
 * cell. A column past the grid is held to its last column; a row below the drawn
 * document (a longer version of the page, in another visit) is counted, not drawn, so
 * the page can say how many clicks it could not place.
 */
export function heatSpots(
  cells: readonly GridCell[],
  grid: { columns: number; rowPx: number },
  doc: { width: number; height: number }
): { spots: HeatSpot[]; outside: number } {
  const columns = Math.max(1, grid.columns);
  const max = cells.reduce((m, c) => Math.max(m, c.count), 0);
  const spots: HeatSpot[] = [];
  let outside = 0;
  if (max <= 0 || doc.width <= 0 || doc.height <= 0) return { spots, outside };
  for (const cell of cells) {
    const column = Math.min(columns - 1, Math.max(0, cell.x));
    const y = (Math.max(0, cell.y) + 0.5) * grid.rowPx;
    if (y > doc.height) {
      outside += cell.count;
      continue;
    }
    spots.push({ x: ((column + 0.5) * doc.width) / columns, y, weight: cell.count / max });
  }
  return { spots, outside };
}

/** How far a spot's glow reaches, in document pixels: one and a half cells. */
export const spotRadius = (grid: { columns: number; rowPx: number }, docWidth: number): number =>
  1.5 * Math.max(grid.rowPx, docWidth / Math.max(1, grid.columns));

export const spotAlpha = (weight: number): number =>
  MIN_ALPHA + (MAX_ALPHA - MIN_ALPHA) * Math.min(1, Math.max(0, weight));

export const spotTone = (weight: number): "hot" | "warm" => (weight >= HOT_WEIGHT ? "hot" : "warm");

/** Browsers refuse canvases past these (Safari's area cap is the tightest). */
const MAX_SIDE = 16_384;
const MAX_AREA = 16_777_216;

/**
 * The device-pixel ratio to draw a `cssWidth` × `cssHeight` canvas at: the screen's,
 * unless that would make a canvas the browser will not allocate, in which case as much
 * of it as fits (a long page is drawn a little softer rather than not at all).
 */
export function canvasRatio(cssWidth: number, cssHeight: number, dpr: number): number {
  if (cssWidth <= 0 || cssHeight <= 0) return dpr;
  const bySide = MAX_SIDE / Math.max(cssWidth, cssHeight);
  const byArea = Math.sqrt(MAX_AREA / (cssWidth * cssHeight));
  return Math.min(dpr, bySide, byArea);
}

/**
 * A theme colour with an alpha, for a canvas gradient. The console's tokens resolve to
 * hex (`--status-error: var(--red-700)`); `rgb()` is accepted too. Anything else is
 * returned as it is, at full strength: a heat layer in the wrong alpha beats none.
 */
export function withAlpha(color: string, alpha: number): string {
  const a = Math.min(1, Math.max(0, alpha));
  const hex = color.trim().match(/^#([0-9a-f]{3}|[0-9a-f]{6})$/i);
  if (hex) {
    const h = hex[1].length === 3 ? hex[1].replace(/./g, (c) => c + c) : hex[1];
    const [r, g, b] = [0, 2, 4].map((i) => Number.parseInt(h.slice(i, i + 2), 16));
    return `rgba(${r}, ${g}, ${b}, ${a})`;
  }
  const rgb = color.trim().match(/^rgba?\(\s*(\d+)[\s,]+(\d+)[\s,]+(\d+)/i);
  if (rgb) return `rgba(${rgb[1]}, ${rgb[2]}, ${rgb[3]}, ${a})`;
  return color;
}

/**
 * Where the heat layer lies on the drawn document, in document pixels: over the whole
 * document, or over the one region that scrolls when the clicks were placed in one.
 */
export type HeatLayer = { left: number; top: number; width: number; height: number };

export const documentLayer = (doc: { width: number; height: number }): HeatLayer => ({
  left: 0,
  top: 0,
  width: doc.width,
  height: doc.height
});

/**
 * A scrolling region's layer, once it is laid out at full length: its box's offset in
 * the document (its viewport rect plus how far the document is scrolled) and its whole
 * content's size. The recorder measures a click from the same box top and left, plus
 * the region's own scroll, so a cell's place in the layer is its place in the content.
 */
export function regionLayer(
  rect: { left: number; top: number },
  documentScroll: { x: number; y: number },
  content: { width: number; height: number }
): HeatLayer {
  return {
    left: rect.left + documentScroll.x,
    top: rect.top + documentScroll.y,
    width: content.width,
    height: content.height
  };
}

/**
 * The styles (set `!important`, to win over the page's own) that let a scrolling region
 * show all its content, and let each box around it grow with it up to `<html>`, so the
 * document is as long as the region's content.
 *
 * Only downward: each box keeps the `width` it was drawn at, because a click's `x` is a
 * share of the region's width and a narrower region would move every spot. And a fixed
 * or sticky box is outside the document's flow and would not make it any longer, so it
 * becomes `relative`: back in the flow, and still the box its absolutely placed children
 * are placed against (its kept width stops it shrinking to its content once in flow).
 */
export function expandStyles(computedPosition: string, width: number): Record<string, string> {
  const styles: Record<string, string> = {
    overflow: "visible",
    height: "auto",
    "max-height": "none",
    width: `${width}px`
  };
  if (computedPosition === "fixed" || computedPosition === "sticky") styles.position = "relative";
  return styles;
}
