/**
 * Query keys for a custom app's session insights: recordings, the live view,
 * heatmaps, AI-written notes and survey answers.
 *
 * Kept beside the hooks that use them rather than in `queryKey.ts`, which is past
 * its size limit. They keep the `["customApps", …]` prefix every other custom-app
 * key has, so an invalidation of `customApps` reaches them the same way.
 */
type HeatmapQueryKey = { device: string; hours: number; environment: string };

export const sessionInsightsKeys = {
  /** Every read built from one app's recordings, other than a recording itself: the
   *  lists, the people and other facets, forms, heatmaps, and the AI notes that cite
   *  them. The prefixes a person's delete refetches. */
  readsOfRecordings: (orgSlug: string, appSlug: string) =>
    [
      ["customApps", "replays", orgSlug, appSlug, "list"],
      ["customApps", "replays", orgSlug, appSlug, "facets"],
      ["customApps", "forms", orgSlug, appSlug],
      ["customApps", "heatmaps", orgSlug, appSlug],
      ["customApps", "insightNotes", orgSlug, appSlug]
    ] as const,
  replayList: (
    orgSlug: string,
    appSlug: string,
    query: { hours: number; limit: number; environment: string; filters?: object }
  ) => ["customApps", "replays", orgSlug, appSlug, "list", query] as const,
  /** What one window's list can be narrowed to. */
  replayFacets: (orgSlug: string, appSlug: string, query: { hours: number; environment: string }) =>
    ["customApps", "replays", orgSlug, appSlug, "facets", query] as const,
  /** The forms people used, and one form's fields. */
  forms: (orgSlug: string, appSlug: string, query: { hours: number; environment: string }) =>
    ["customApps", "forms", orgSlug, appSlug, "list", query] as const,
  formFields: (
    orgSlug: string,
    appSlug: string,
    query: { hours: number; environment: string; path: string; form: string }
  ) => ["customApps", "forms", orgSlug, appSlug, "fields", query] as const,
  /** Every recording read of one app: dropped, not refetched, when a delete removes them. */
  replayRecordings: (orgSlug: string, appSlug: string) =>
    ["customApps", "replays", orgSlug, appSlug, "recording"] as const,
  replayRecording: (orgSlug: string, appSlug: string, recordingId: string, environment: string) =>
    ["customApps", "replays", orgSlug, appSlug, "recording", recordingId, environment] as const,
  /** One live view's feed of a recording: each read takes the chunks after the last.
   *  `watch` tells one viewing from the next, so a reopened view starts over. */
  replayLiveFeed: (
    orgSlug: string,
    appSlug: string,
    recordingId: string,
    environment: string,
    watch: number
  ) =>
    [
      "customApps",
      "replays",
      orgSlug,
      appSlug,
      "liveFeed",
      recordingId,
      environment,
      watch
    ] as const,
  /** Who is in the app now. */
  replayLiveViewers: (orgSlug: string, appSlug: string, environment: string) =>
    ["customApps", "replays", orgSlug, appSlug, "live", environment] as const,
  heatmapScreens: (orgSlug: string, appSlug: string, query: HeatmapQueryKey) =>
    ["customApps", "heatmaps", orgSlug, appSlug, "screens", query] as const,
  heatmap: (orgSlug: string, appSlug: string, path: string, query: HeatmapQueryKey) =>
    ["customApps", "heatmaps", orgSlug, appSlug, "screen", path, query] as const,
  /** AI-written notes of one kind, and one key of it (`""` = the latest). */
  insightNotes: (
    orgSlug: string,
    appSlug: string,
    kind: string,
    key: string,
    environment: string
  ) => ["customApps", "insightNotes", orgSlug, appSlug, kind, key, environment] as const,
  /** The app's survey answers (`oxy-survey` usage events) over `days`. */
  surveyAnswers: (id: string, days: number) => ["customApps", "surveyAnswers", id, days] as const,
  /** The production build's own `oxy-app.json`, read from the app's URL. */
  buildManifest: (id: string, appUrl: string) =>
    ["customApps", "buildManifest", id, appUrl] as const
};
