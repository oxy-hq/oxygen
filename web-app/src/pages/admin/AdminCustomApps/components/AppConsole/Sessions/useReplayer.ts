import { type RefObject, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { type eventWithTime, Replayer, ReplayerEvents } from "rrweb";
import { firstPageAt, frameOffset } from "./replayFrame";
import { recordingSpan, type Viewport, viewportOf } from "./timeline";

/** How often the clock reads the player while it plays. */
const TICK_MS = 100;
/** Until a recording says its size (a recording always does, in its first Meta event). */
const FALLBACK_VIEWPORT: Viewport = { width: 1280, height: 800 };

type Handler = (payload?: unknown) => void;

export type ReplayerControls = {
  /** The element the player mounts into. React renders nothing inside it. */
  stageRef: RefObject<HTMLDivElement | null>;
  /** rrweb's own wrapper around the replay iframe, once mounted: what gets scaled. */
  wrapper: HTMLDivElement | null;
  /** The recorded page's viewport, as of the playhead. */
  viewport: Viewport;
  playing: boolean;
  /** rrweb is fast-forwarding through a stretch with no input. */
  skipping: boolean;
  /** Milliseconds from the first event. */
  current: number;
  total: number;
  toggle: () => void;
  seek: (at: number) => void;
};

const clamp = (at: number, total: number) => Math.min(total, Math.max(0, at));

const isViewport = (value: unknown): value is Viewport =>
  typeof value === "object" &&
  value !== null &&
  typeof (value as Viewport).width === "number" &&
  typeof (value as Viewport).height === "number";

/**
 * A `Replayer` over `events` inside `root`, reporting what it does through `on`, and
 * how to take it down: listeners off first, so a late callback reaches nothing, then
 * `destroy()`, which pauses its timer and removes its iframe from `root`.
 */
function mountReplayer(
  root: HTMLElement,
  events: eventWithTime[],
  settings: { speed: number; skipInactive: boolean },
  on: {
    onResize: (size: Viewport) => void;
    onPlaying: (playing: boolean) => void;
    onSkipping: (skipping: boolean) => void;
    onFinish: () => void;
  }
): { replayer: Replayer; unmount: () => void } {
  const replayer = new Replayer(events, { root, ...settings, showWarning: false });
  replayer.iframe.style.border = "0";
  const listeners: [ReplayerEvents, Handler][] = [
    [
      ReplayerEvents.Resize,
      (size) => {
        if (isViewport(size)) on.onResize({ width: size.width, height: size.height });
      }
    ],
    [ReplayerEvents.Start, () => on.onPlaying(true)],
    [ReplayerEvents.Pause, () => on.onPlaying(false)],
    [
      ReplayerEvents.Finish,
      () => {
        on.onPlaying(false);
        on.onFinish();
      }
    ],
    [ReplayerEvents.SkipStart, () => on.onSkipping(true)],
    [ReplayerEvents.SkipEnd, () => on.onSkipping(false)]
  ];
  for (const [name, handler] of listeners) replayer.on(name, handler);
  return {
    replayer,
    unmount: () => {
      for (const [name, handler] of listeners) replayer.off(name, handler);
      replayer.destroy();
    }
  };
}

/**
 * One rrweb `Replayer` over `events`, mounted into `stageRef`, for as long as the
 * component that holds it is mounted. It is destroyed on unmount and before a new
 * recording mounts, which removes its iframe and stops its timer, and its listeners
 * come off first so a late callback cannot reach a component that is gone.
 */
export function useReplayer(
  events: eventWithTime[],
  { speed, skipInactive }: { speed: number; skipInactive: boolean }
): ReplayerControls {
  const stageRef = useRef<HTMLDivElement>(null);
  const replayerRef = useRef<Replayer | null>(null);
  const settings = useRef({ speed, skipInactive });
  const [wrapper, setWrapper] = useState<HTMLDivElement | null>(null);
  const [viewport, setViewport] = useState(() => viewportOf(events) ?? FALLBACK_VIEWPORT);
  const [playing, setPlaying] = useState(false);
  const [skipping, setSkipping] = useState(false);
  const [current, setCurrent] = useState(0);
  const total = useMemo(() => recordingSpan(events).total, [events]);
  const firstPage = useMemo(() => firstPageAt(events), [events]);

  useEffect(() => {
    settings.current = { speed, skipInactive };
  }, [speed, skipInactive]);

  useEffect(() => {
    const root = stageRef.current;
    if (!root || events.length < 2) return;
    const mounted = mountReplayer(root, events, settings.current, {
      onResize: setViewport,
      onPlaying: setPlaying,
      onSkipping: setSkipping,
      onFinish: () => setCurrent(total)
    });
    replayerRef.current = mounted.replayer;
    setWrapper(mounted.replayer.wrapper);
    return () => {
      mounted.unmount();
      replayerRef.current = null;
      setWrapper(null);
      setPlaying(false);
      setSkipping(false);
      setCurrent(0);
    };
  }, [events, total]);

  useEffect(() => {
    replayerRef.current?.setConfig({ speed });
  }, [speed]);

  useEffect(() => {
    replayerRef.current?.setConfig({ skipInactive });
  }, [skipInactive]);

  // The clock runs only while playing: a paused player has nothing to report.
  useEffect(() => {
    if (!playing) return;
    const id = window.setInterval(() => {
      const replayer = replayerRef.current;
      if (replayer) setCurrent(clamp(replayer.getCurrentTime(), total));
    }, TICK_MS);
    return () => window.clearInterval(id);
  }, [playing, total]);

  const seek = useCallback(
    (at: number) => {
      const replayer = replayerRef.current;
      if (!replayer) return;
      const to = clamp(at, total);
      // rrweb is handed the frame that shows `to` itself (`frameOffset`): handed `to`, a
      // paused player drops what happened at `to` and, at 0:00, keeps the screen it was
      // on. `pause(offset)` shows that frame and stays paused; `play` carries on from it.
      // The clock reads `to`.
      const frame = frameOffset(to, firstPage);
      if (replayer.service.state.matches("playing")) replayer.play(frame);
      else replayer.pause(frame);
      setCurrent(to);
    },
    [total, firstPage]
  );

  const toggle = useCallback(() => {
    const replayer = replayerRef.current;
    if (!replayer) return;
    if (replayer.service.state.matches("playing")) {
      replayer.pause();
      setCurrent(clamp(replayer.getCurrentTime(), total));
      return;
    }
    // From where it stands, or from the start once it has played to the end; from the
    // frame a seek drew there, so rrweb carries on from the page shown rather than
    // rebuilding it. Not `getCurrentTime()`: before the first play it is not yet
    // measured from the start.
    replayer.play(frameOffset(current >= total ? 0 : current, firstPage));
  }, [current, total, firstPage]);

  return { stageRef, wrapper, viewport, playing, skipping, current, total, toggle, seek };
}
