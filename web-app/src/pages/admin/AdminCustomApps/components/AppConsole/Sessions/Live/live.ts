import type { LiveViewer } from "@/services/api/appReplays";

/**
 * Who is in the app now, and when a watched person has gone. Pure.
 *
 * Live is behind by design: the recorder sends a chunk every few seconds and the index
 * is written every fifteen, so what a watcher sees is about twenty seconds old.
 */

/** Roughly how far behind a live view is: what the page tells the watcher. */
export const LIVE_BEHIND_SECONDS = 20;
/** No new chunk for this long and the person has left (or closed the tab). */
export const LEFT_AFTER_MS = 90_000;

export type ScreenNow = { path: string; people: number };

/** The screens people are on now, the busiest first, then by path. */
export function screensNow(viewers: readonly Pick<LiveViewer, "currentPath">[]): ScreenNow[] {
  const counts = new Map<string, number>();
  for (const v of viewers) {
    const path = v.currentPath || "/";
    counts.set(path, (counts.get(path) ?? 0) + 1);
  }
  return [...counts]
    .map(([path, people]) => ({ path, people }))
    .sort((a, b) => b.people - a.people || a.path.localeCompare(b.path));
}

/** The person has sent nothing new for `LEFT_AFTER_MS`. */
export const hasLeft = (lastNewAt: number, now: number): boolean =>
  now - lastNewAt >= LEFT_AFTER_MS;

/** A live view's clock: when something new last came, and when they went quiet. */
export type LiveState = { lastNewAt: number; leftAt: number | null };

/**
 * What one read does to a live view. Anything new says the person is there: the quiet
 * clock starts again and a "left" clears, so a view that called them gone picks up
 * when the same recording goes on. A read with nothing new, `LEFT_AFTER_MS` after the
 * last thing they sent, calls them gone as of then. The same state back when nothing
 * changed, so React does not render again.
 */
export function afterRead(state: LiveState, newEvents: number, now: number): LiveState {
  if (newEvents > 0) return { lastNewAt: now, leftAt: null };
  if (state.leftAt === null && hasLeft(state.lastNewAt, now)) {
    return { ...state, leftAt: state.lastNewAt };
  }
  return state;
}

/**
 * The time a live replayer starts from: the newest event read so far. rrweb applies
 * every event older than its live baseline at once and plays the newer ones as they
 * come, so starting from the newest shows the page as it is now, rather than replaying
 * the whole session from its first event in real time and never catching up.
 */
export function liveBaseline(events: readonly { timestamp: number }[]): number | null {
  let newest: number | null = null;
  for (const e of events) {
    if (Number.isFinite(e.timestamp) && (newest === null || e.timestamp > newest))
      newest = e.timestamp;
  }
  return newest;
}

/** "1 person" / "3 people". */
export const peopleCount = (n: number): string =>
  `${n.toLocaleString()} ${n === 1 ? "person" : "people"}`;

/**
 * The person's page is on screen but sent nothing in the last minute. The recorder sends
 * nothing while nothing changes, so a person reading a screen is idle, not gone; the
 * server lists them for fifteen minutes after their last chunk. A server older than the
 * field lists active people only.
 */
export const isIdle = (viewer: Pick<LiveViewer, "idleSeconds">): boolean =>
  typeof viewer.idleSeconds === "number";

/** "Idle 4 min": whole minutes, and at least one (nobody is idle before a minute). */
export const idleLabel = (seconds: number): string =>
  `Idle ${Math.max(1, Math.floor(seconds / 60)).toLocaleString()} min`;

/**
 * How many people the live rows hold, active and idle: a person with two tabs is one
 * person, and one active tab makes them active, however many others are idle.
 */
export function livePeople<T extends Pick<LiveViewer, "idleSeconds" | "userId" | "recordingId">>(
  viewers: readonly T[]
): { active: number; idle: number } {
  const who = (v: T) => v.userId || v.recordingId;
  const active = new Set(viewers.filter((v) => !isIdle(v)).map(who));
  const idle = new Set(viewers.filter((v) => isIdle(v) && !active.has(who(v))).map(who));
  return { active: active.size, idle: idle.size };
}

/** Active people first, then idle ones, each in the order given (the newest first). */
export function activeThenIdle<T extends Pick<LiveViewer, "idleSeconds">>(
  viewers: readonly T[]
): { active: T[]; idle: T[] } {
  const active: T[] = [];
  const idle: T[] = [];
  for (const v of viewers) (isIdle(v) ? idle : active).push(v);
  return { active, idle };
}
