import { type ReplayEvent, recordingSpan } from "./timeline";

/** rrweb's `EventType.FullSnapshot`. */
const FULL_SNAPSHOT = 2;

/**
 * How far past a time a frame is drawn. rrweb's `play(offset)` and `pause(offset)` replay
 * at once only the events strictly older than `offset` (its player machine's `play`:
 * `event.timestamp < baselineTime`); the rest `play` schedules and `pause` drops. The
 * recorder stamps events in whole milliseconds, so half of one past a time draws every
 * event at that time and none after it.
 */
const JUST_PAST_MS = 0.5;

/**
 * When the first page was drawn: the first full snapshot, in milliseconds after the
 * first event; 0 for a recording without one. Before it there is no page to show,
 * only the Meta event that says its size.
 */
export function firstPageAt(events: readonly ReplayEvent[]): number {
  const { start } = recordingSpan(events);
  let first = Number.POSITIVE_INFINITY;
  for (const e of events) {
    if (e.type === FULL_SNAPSHOT && e.timestamp < first) first = e.timestamp;
  }
  return Number.isFinite(first) ? first - start : 0;
}

/**
 * The offset to hand rrweb for the frame at `at`: everything that happened at or before
 * `at`, and never earlier than the first page. Handed `at` itself, a paused rrweb leaves
 * out what happened at `at` (a screen change at its own moment, the last event at the
 * end), and at or before the first full snapshot it draws nothing, so the stage keeps
 * whatever screen it was on.
 */
export const frameOffset = (at: number, firstPage: number): number =>
  Math.max(at, firstPage) + JUST_PAST_MS;
