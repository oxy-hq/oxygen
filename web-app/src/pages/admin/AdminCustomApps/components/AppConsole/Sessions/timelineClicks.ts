/**
 * Clicks and rage clicks, read out of a recording's rrweb events. Pure; `timeline.ts`
 * re-exports it, so the player and its tests read one module.
 */
import type { ReplayEvent } from "./timeline";

/** rrweb's `EventType.IncrementalSnapshot`. */
const INCREMENTAL = 3;
/** rrweb's `EventType.Custom`: the recorder's own events (`oxy-*`). */
const CUSTOM = 5;
/** The recorder revision that judges rage clicks itself and writes `oxy-rage`. */
const JUDGING_REV = 2;
/** `IncrementalSource.MouseInteraction` and `MouseInteractions.Click`. A tap fires one too. */
const SOURCE_MOUSE_INTERACTION = 2;
const INTERACTION_CLICK = 2;

/** Clicks this close in time and space are one burst; three in a burst is a rage click. */
export const RAGE_WINDOW_MS = 1_000;
export const RAGE_RADIUS_PX = 32;
export const RAGE_MIN_CLICKS = 3;

export type Click = { at: number; x: number; y: number };

export type RageBurst = { at: number; clicks: number };

const record = (value: unknown): Record<string, unknown> | null =>
  typeof value === "object" && value !== null ? (value as Record<string, unknown>) : null;

const num = (value: unknown): number | null =>
  typeof value === "number" && Number.isFinite(value) ? value : null;

/** Every click and tap, from rrweb's own mouse-interaction events. */
export function clicksOf(events: readonly ReplayEvent[], start = 0): Click[] {
  const out: Click[] = [];
  for (const e of events) {
    if (e.type !== INCREMENTAL) continue;
    const d = record(e.data);
    if (d?.source !== SOURCE_MOUSE_INTERACTION || d.type !== INTERACTION_CLICK) continue;
    out.push({ at: e.timestamp - start, x: num(d.x) ?? 0, y: num(d.y) ?? 0 });
  }
  return out;
}

/**
 * Rage bursts in `clicks`, in order. A burst is a run of clicks each within
 * `RAGE_WINDOW_MS` and `RAGE_RADIUS_PX` of the one before; it counts once from its
 * third click however long it runs, and starts at its first.
 */
export function rageBursts(clicks: readonly Click[]): RageBurst[] {
  const bursts: RageBurst[] = [];
  let runStart = 0;
  for (let i = 1; i <= clicks.length; i += 1) {
    const prev = clicks[i - 1];
    const next = clicks[i];
    const close =
      next !== undefined &&
      Math.abs(next.at - prev.at) <= RAGE_WINDOW_MS &&
      Math.hypot(next.x - prev.x, next.y - prev.y) <= RAGE_RADIUS_PX;
    if (close) continue;
    const run = i - runStart;
    if (run >= RAGE_MIN_CLICKS) bursts.push({ at: clicks[runStart].at, clicks: run });
    runStart = i;
  }
  return bursts;
}

type RecorderEvent = { tag: string; payload: Record<string, unknown> };

/** A recorder event's tag and payload; `null` for any other event. */
function recorderEvent(e: ReplayEvent): RecorderEvent | null {
  if (e.type !== CUSTOM) return null;
  const d = record(e.data);
  return typeof d?.tag === "string" ? { tag: d.tag, payload: record(d.payload) ?? {} } : null;
}

/**
 * Whether the recorder judged this recording's rage clicks itself. Revision 2 says so
 * in the `oxy-meta` it writes at its start, and is the only one that writes `oxy-rage`,
 * so either is enough when the other was in a lost chunk. A recording is one page load,
 * so one recorder made all of it.
 */
export function recorderJudgesRage(events: readonly ReplayEvent[]): boolean {
  for (const e of events) {
    const c = recorderEvent(e);
    if (c?.tag === "oxy-rage") return true;
    if (c?.tag === "oxy-meta" && (num(c.payload.rev) ?? 1) >= JUDGING_REV) return true;
  }
  return false;
}

/** One burst per `oxy-rage`, at the click that made the run a burst. */
function judgedBursts(events: readonly ReplayEvent[], start: number): RageBurst[] {
  const bursts: RageBurst[] = [];
  for (const e of events) {
    const c = recorderEvent(e);
    if (c?.tag !== "oxy-rage") continue;
    bursts.push({ at: e.timestamp - start, clicks: num(c.payload.n) ?? RAGE_MIN_CLICKS });
  }
  return bursts;
}

/**
 * A recording's rage bursts, as the server counts them for its row. From revision 2 the
 * recorder judges them as they happen (`oxy-rage`): a press the page answered, a
 * keyboard press and the click a label echoes onto its input are left out, none of
 * which rrweb's clicks can tell apart, and a burst a chunk boundary splits is still
 * one. An older recording keeps the rule over rrweb's clicks (`rageBursts`).
 */
export function rageOf(events: readonly ReplayEvent[], start = 0): RageBurst[] {
  return recorderJudgesRage(events)
    ? judgedBursts(events, start)
    : rageBursts(clicksOf(events, start));
}
