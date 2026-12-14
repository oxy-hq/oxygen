/**
 * What the Sessions page shows, as its address says: `?tab=` and `?recording=`.
 *
 * A recording in the address wins: a link from Feedback or from an AI digest names
 * one recording and nothing else, and must land on it, in the Recordings tab, whatever
 * tab the page was last on. Choosing another tab lets the recording go.
 */
export type SessionsTab = "recordings" | "heatmaps" | "forms" | "live" | "insights";

export const SESSIONS_TABS: readonly { id: SessionsTab; label: string }[] = [
  { id: "recordings", label: "Recordings" },
  { id: "heatmaps", label: "Heatmaps" },
  { id: "forms", label: "Forms" },
  { id: "live", label: "Live" },
  { id: "insights", label: "Insights" }
];

const TAB = "tab";
const RECORDING = "recording";

export type SessionsView = { tab: SessionsTab; recording: string | null };

export function readSessionsView(params: URLSearchParams): SessionsView {
  const recording = params.get(RECORDING) || null;
  if (recording) return { tab: "recordings", recording };
  const tab = SESSIONS_TABS.find((t) => t.id === params.get(TAB))?.id ?? "recordings";
  return { tab, recording: null };
}

/** `current` with the tab or recording changed; every other parameter (`?env=`) kept. */
export function writeSessionsView(
  current: URLSearchParams,
  patch: { tab: SessionsTab } | { recording: string | null }
): URLSearchParams {
  const next = new URLSearchParams(current);
  if ("tab" in patch) {
    next.delete(RECORDING);
    if (patch.tab === "recordings") next.delete(TAB);
    else next.set(TAB, patch.tab);
  } else {
    next.delete(TAB);
    if (patch.recording) next.set(RECORDING, patch.recording);
    else next.delete(RECORDING);
  }
  return next;
}
