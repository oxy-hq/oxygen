import "rrweb/dist/style.css";
import { type RefObject, useEffect, useLayoutEffect, useMemo, useRef } from "react";
import type { eventWithTime } from "rrweb";
import type { Heatmap } from "@/services/api/appHeatmaps";
import { useElementWidth } from "../../AppMap/useElementWidth";
import {
  canvasRatio,
  documentLayer,
  type HeatSpot,
  heatSpots,
  spotAlpha,
  spotRadius,
  spotTone,
  withAlpha
} from "./heat";
import { useSnapshotReplay } from "./useSnapshotReplay";

/** The page view never grows taller than this share of the window; it scrolls instead. */
const MAX_HEIGHT_SHARE = 0.7;

/** Where the layer was laid: the document, the scrolling region, or the document because
 *  the region named was not in this recording's page. `pending` until measured. */
export type HeatPlacement = "document" | "region" | "missing" | "pending";

/**
 * A screen with its clicks on it: the page drawn from a recording, paused at a moment
 * someone clicked there, at its full length, with the click grid painted over it as a
 * heat layer. The page is scaled to the panel's width and scrolls in it, and the layer
 * scrolls with it, because both are one scaled box.
 *
 * When the clicks were placed in a scrolling region (`heatmap.scroller`), the region is
 * laid out at its full length and the layer lies over it alone; when the page has no
 * such region any more, the layer falls back to the whole document and says so.
 */
export const HeatmapStage = ({
  events,
  atMs,
  heatmap,
  onPlaced
}: {
  events: eventWithTime[];
  atMs: number;
  heatmap: Pick<Heatmap, "cells" | "columns" | "rowPx" | "scroller">;
  /** Where the layer was laid, and how many clicks fell past its end, once measured. */
  onPlaced?: (placed: { placement: HeatPlacement; outside: number }) => void;
}) => {
  const scroller = heatmap.scroller ?? "";
  const snapshot = useSnapshotReplay(events, atMs, scroller);
  const box = useRef<HTMLDivElement>(null);
  const canvas = useRef<HTMLCanvasElement>(null);
  const width = useElementWidth(box);
  const vw = snapshot.viewport.width;
  const doc = snapshot.page ?? snapshot.viewport;
  const scale = width > 0 ? Math.min(1, width / vw) : 0;
  const layer = snapshot.region ?? documentLayer(doc);
  const placement: HeatPlacement = !scroller
    ? "document"
    : snapshot.region
      ? "region"
      : snapshot.regionMissing
        ? "missing"
        : "pending";
  const { left, top, width: layerWidth, height: layerHeight } = layer;
  const { spots, outside } = useMemo(
    () => heatSpots(heatmap.cells, heatmap, { width: layerWidth, height: layerHeight }),
    [heatmap, layerWidth, layerHeight]
  );

  // The page is laid out at its full length inside the iframe, so nothing scrolls in
  // there: the panel scrolls the whole scaled box, page and layer together.
  useLayoutEffect(() => {
    if (snapshot.iframe) snapshot.iframe.style.height = `${doc.height}px`;
    if (!snapshot.wrapper) return;
    snapshot.wrapper.style.transformOrigin = "0 0";
    snapshot.wrapper.style.transform = `scale(${scale})`;
  }, [snapshot.iframe, snapshot.wrapper, doc.height, scale]);

  useEffect(() => {
    if (snapshot.page) onPlaced?.({ placement, outside });
  }, [snapshot.page, placement, outside, onPlaced]);

  usePaintHeat(canvas, spots, {
    scale,
    doc: { width: layerWidth, height: layerHeight },
    radius: spotRadius(heatmap, layerWidth)
  });

  return (
    <div
      ref={box}
      className='overflow-y-auto bg-muted/40'
      style={{ maxHeight: Math.round(window.innerHeight * MAX_HEIGHT_SHARE) }}
      data-testid='admin-app-heatmap-stage'
      data-placement={placement}
    >
      <div
        className='relative mx-auto overflow-hidden bg-background'
        style={{ width: Math.round(vw * scale), height: Math.round(doc.height * scale) }}
      >
        {/* rrweb mounts its wrapper in here; React renders nothing inside it. */}
        <div ref={snapshot.stageRef} className='absolute inset-0' />
        <canvas
          ref={canvas}
          aria-hidden
          className='pointer-events-none absolute'
          style={{
            left: left * scale,
            top: top * scale,
            width: layerWidth * scale,
            height: layerHeight * scale
          }}
          data-testid='admin-app-heatmap-layer'
        />
      </div>
    </div>
  );
};

/**
 * Paint `spots` (pixels of the layer) onto `canvas` at `scale`, in the console's own warning
 * and error colours, read from the theme so the layer follows light and dark. A canvas
 * cannot read a CSS variable itself, so they are read here and turned into rgba.
 */
function usePaintHeat(
  canvasRef: RefObject<HTMLCanvasElement | null>,
  spots: HeatSpot[],
  { scale, doc, radius }: { scale: number; doc: { width: number; height: number }; radius: number }
) {
  useEffect(() => {
    const el = canvasRef.current;
    if (!el || scale <= 0) return;
    const cssWidth = doc.width * scale;
    const cssHeight = doc.height * scale;
    const ratio = canvasRatio(cssWidth, cssHeight, window.devicePixelRatio || 1);
    el.width = Math.max(1, Math.round(cssWidth * ratio));
    el.height = Math.max(1, Math.round(cssHeight * ratio));
    const ctx = el.getContext("2d");
    if (!ctx) return;
    const theme = getComputedStyle(el);
    const hot = theme.getPropertyValue("--status-error").trim();
    const warm = theme.getPropertyValue("--status-warning").trim();
    if (!hot || !warm) return;
    // Draw in layer pixels; the transform takes them to the scaled canvas.
    ctx.setTransform(ratio * scale, 0, 0, ratio * scale, 0, 0);
    ctx.clearRect(0, 0, doc.width, doc.height);
    for (const spot of spots) {
      const color = spotTone(spot.weight) === "hot" ? hot : warm;
      const glow = ctx.createRadialGradient(spot.x, spot.y, 0, spot.x, spot.y, radius);
      glow.addColorStop(0, withAlpha(color, spotAlpha(spot.weight)));
      glow.addColorStop(1, withAlpha(color, 0));
      ctx.fillStyle = glow;
      ctx.fillRect(spot.x - radius, spot.y - radius, radius * 2, radius * 2);
    }
  }, [canvasRef, spots, scale, doc.width, doc.height, radius]);
}
