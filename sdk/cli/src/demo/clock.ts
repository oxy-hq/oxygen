/**
 * `--today`: this process, and every page it serves, live on another day.
 *
 * The rows, the app's own tables (Postgres asks this process what time it is),
 * its functions and its pages all have to agree on what today is, or a list of
 * "this week" is empty for no reason a person could see.
 */

import { startDateAt } from "../checks/page-clock.js";
import { usageError } from "../util/errors.js";

/** Noon in UTC: the same day almost wherever the person is. */
const NOON = "T12:00:00Z";

/** The instant `day` (`2026-12-08`) stands for. */
export function instantOn(day: string): number {
  const instant = Date.parse(`${day}${NOON}`);
  // February 30 is read as March 2.
  if (instant && new Date(instant).toISOString().startsWith(day)) return instant;
  throw usageError(`\`${day}\` is not a day`, "write it as --today 2026-12-08");
}

/** From now on it is `instant` in this process, and time goes on from there. Gives back how to undo it. */
export function moveClock(instant: number): () => void {
  const real = globalThis.Date;
  startDateAt(instant);
  return () => {
    globalThis.Date = real;
  };
}

/** The same for a page, for its `<head>`. */
export const clockScript = (instant: number): string =>
  `<script>(${String(startDateAt)})(${instant})</script>`;
