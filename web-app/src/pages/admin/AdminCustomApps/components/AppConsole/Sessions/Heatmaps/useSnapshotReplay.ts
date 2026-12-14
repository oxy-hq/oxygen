import { useEffect, useRef, useState } from "react";
import { type eventWithTime, Replayer, ReplayerEvents } from "rrweb";
import { recordingSpan, type Viewport, viewportOf } from "../timeline";
import type { HeatLayer } from "./heat";
import { expandRegion } from "./region";

const FALLBACK_VIEWPORT: Viewport = { width: 1280, height: 800 };
/** When the drawn page is measured: at once, then after late stylesheets and images settle. */
const MEASURE_AT_MS = [50, 400, 1500];

const isViewport = (value: unknown): value is Viewport =>
  typeof value === "object" &&
  value !== null &&
  typeof (value as Viewport).width === "number" &&
  typeof (value as Viewport).height === "number";

const sameLayer = (a: HeatLayer | null, b: HeatLayer | null) =>
  a === b ||
  (!!a &&
    !!b &&
    a.left === b.left &&
    a.top === b.top &&
    a.width === b.width &&
    a.height === b.height);

/**
 * One frame of a recording, held still: the page as it was at `atMs` (a timestamp in
 * the recording), drawn by rrweb and paused there, with no skipping and no cursor
 * trail. `page` is the drawn document's own size once measured: what a heat layer is
 * laid over, and taller than the viewport for any page that scrolls.
 *
 * With a `scroller` (the region the clicks were placed in), that region is laid out at
 * its full length first, so the document grows with it, and `region` says where it now
 * lies; `regionMissing` when this recording's page does not have it.
 */
export function useSnapshotReplay(events: eventWithTime[], atMs: number, scroller = "") {
  const stageRef = useRef<HTMLDivElement>(null);
  const [wrapper, setWrapper] = useState<HTMLDivElement | null>(null);
  const [iframe, setIframe] = useState<HTMLIFrameElement | null>(null);
  const [viewport, setViewport] = useState(() => viewportOf(events) ?? FALLBACK_VIEWPORT);
  const [page, setPage] = useState<Viewport | null>(null);
  const [region, setRegion] = useState<HeatLayer | null>(null);
  const [regionMissing, setRegionMissing] = useState(false);

  useEffect(() => {
    const root = stageRef.current;
    if (!root || events.length < 2) return;
    const replayer = new Replayer(events, {
      root,
      showWarning: false,
      mouseTail: false,
      skipInactive: false
    });
    replayer.iframe.style.border = "0";
    const onResize = (size?: unknown) => {
      if (isViewport(size)) setViewport({ width: size.width, height: size.height });
    };
    replayer.on(ReplayerEvents.Resize, onResize);
    const { start, total } = recordingSpan(events);
    replayer.pause(Math.min(total, Math.max(0, atMs - start)));
    // The cursor stands where the person's pointer last was: noise over a heatmap.
    replayer.wrapper
      .querySelector<HTMLElement>(".replayer-mouse")
      ?.style.setProperty("display", "none");
    setWrapper(replayer.wrapper);
    setIframe(replayer.iframe);
    // Grow the region first: the document's length is measured after it.
    const measure = () => {
      const doc = replayer.iframe.contentDocument;
      if (!doc || doc.documentElement.scrollWidth <= 0) return;
      const placed = scroller ? expandRegion(doc, scroller) : null;
      const next = {
        width: doc.documentElement.scrollWidth,
        height: doc.documentElement.scrollHeight
      };
      setPage((prev) =>
        prev && prev.width === next.width && prev.height === next.height ? prev : next
      );
      setRegion((prev) => (sameLayer(prev, placed) ? prev : placed));
      setRegionMissing(!!scroller && !placed);
    };
    const timers = MEASURE_AT_MS.map((ms) => window.setTimeout(measure, ms));
    return () => {
      for (const t of timers) window.clearTimeout(t);
      replayer.off(ReplayerEvents.Resize, onResize);
      replayer.destroy();
      setWrapper(null);
      setIframe(null);
      setPage(null);
      setRegion(null);
      setRegionMissing(false);
    };
  }, [events, atMs, scroller]);

  return { stageRef, wrapper, iframe, viewport, page, region, regionMissing };
}
