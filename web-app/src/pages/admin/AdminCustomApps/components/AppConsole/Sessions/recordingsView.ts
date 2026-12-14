import type { ReplaySummary } from "@/services/api/appReplays";

/** How the recordings list is ordered. */
export type RecordingOrder = "newest" | "worth";

export const RECORDING_ORDERS: readonly { value: RecordingOrder; label: string }[] = [
  { value: "newest", label: "Newest" },
  { value: "worth", label: "Worth watching first" }
];

type Troubles = Pick<ReplaySummary, "rageClicks" | "errors" | "networkErrors" | "deadClicks">;

/** A session someone had trouble in: a rage click, an error, a failed request or a dead click. */
export const hasProblems = (s: Troubles): boolean =>
  s.rageClicks + s.errors + s.networkErrors + (s.deadClicks ?? 0) > 0;

/**
 * The list in the order asked for. The server sends it newest first; "worth watching
 * first" sorts by the server's score, highest first, and keeps newest first among equal
 * scores (the sort is stable), so a quiet list reads the same either way.
 */
export function orderRecordings<T extends Pick<ReplaySummary, "score">>(
  replays: readonly T[],
  order: RecordingOrder
): T[] {
  if (order === "newest") return [...replays];
  return [...replays].sort((a, b) => (b.score ?? 0) - (a.score ?? 0));
}

/** The list as shown: narrowed to sessions with problems when asked, then ordered. */
export function shownRecordings(
  replays: readonly ReplaySummary[],
  { problemsOnly, order }: { problemsOnly: boolean; order: RecordingOrder }
): ReplaySummary[] {
  return orderRecordings(problemsOnly ? replays.filter(hasProblems) : replays, order);
}
