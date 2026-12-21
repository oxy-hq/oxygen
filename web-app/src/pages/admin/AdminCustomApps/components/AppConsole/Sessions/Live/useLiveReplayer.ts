import { useCallback, useEffect, useRef, useState } from "react";
import { type eventWithTime, Replayer, ReplayerEvents } from "rrweb";
import type { Viewport } from "../timeline";
import { liveBaseline } from "./live";

const FALLBACK_VIEWPORT: Viewport = { width: 1280, height: 800 };

const isViewport = (value: unknown): value is Viewport =>
  typeof value === "object" &&
  value !== null &&
  typeof (value as Viewport).width === "number" &&
  typeof (value as Viewport).height === "number";

/**
 * An rrweb `Replayer` in live mode, fed batches of events as they arrive.
 *
 * rrweb's live mode (2.4.0): a replayer made with `liveMode: true` and no events, then
 * `startLive(baseline)`, then `addEvent(e)` per event. An event older than the live
 * playhead (`baseline` plus the time since `startLive`) is applied at once; a newer one
 * plays when the replayer's clock reaches it. The baseline is the newest event of the
 * first batch, so the page opens as it is now and later batches play at the pace they
 * happened.
 *
 * `useVirtualDom: false`, because rrweb applies an event older than the playhead as a
 * "sync" cast, and by default a sync DOM change goes into a virtual DOM that only
 * `play()` writes back to the page. Live mode never calls `play()`, so a watcher who
 * opens after the page changed, or a batch that comes in late after a quiet spell, would
 * leave the stage on an old screen under "Live", and every change after it too.
 *
 * A batch is fed once: a component that renders twice with the same batch (React's
 * strict mode does) cannot apply its mutations twice.
 */
export function useLiveReplayer() {
  const stageRef = useRef<HTMLDivElement>(null);
  const replayerRef = useRef<Replayer | null>(null);
  const started = useRef(false);
  const fed = useRef(new WeakSet<object>());
  const [wrapper, setWrapper] = useState<HTMLDivElement | null>(null);
  const [viewport, setViewport] = useState<Viewport>(FALLBACK_VIEWPORT);

  useEffect(() => {
    const root = stageRef.current;
    if (!root) return;
    const replayer = new Replayer([], {
      root,
      liveMode: true,
      useVirtualDom: false,
      showWarning: false
    });
    replayer.iframe.style.border = "0";
    const onResize = (size?: unknown) => {
      if (isViewport(size)) setViewport({ width: size.width, height: size.height });
    };
    replayer.on(ReplayerEvents.Resize, onResize);
    replayerRef.current = replayer;
    started.current = false;
    fed.current = new WeakSet();
    setWrapper(replayer.wrapper);
    return () => {
      replayer.off(ReplayerEvents.Resize, onResize);
      replayer.destroy();
      replayerRef.current = null;
      setWrapper(null);
    };
  }, []);

  const push = useCallback((events: eventWithTime[]) => {
    const replayer = replayerRef.current;
    if (!replayer || events.length === 0 || fed.current.has(events)) return;
    fed.current.add(events);
    if (!started.current) {
      const baseline = liveBaseline(events);
      if (baseline === null) return;
      replayer.startLive(baseline);
      started.current = true;
    }
    for (const event of events) replayer.addEvent(event);
  }, []);

  return { stageRef, wrapper, viewport, push };
}
