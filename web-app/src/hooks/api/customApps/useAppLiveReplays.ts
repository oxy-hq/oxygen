import { useQuery } from "@tanstack/react-query";
import { useRef } from "react";
import { AppReplaysService } from "@/services/api/appReplays";
import { sessionInsightsKeys } from "./sessionInsightsKeys";

/** How often the console asks who is in the app. */
export const LIVE_VIEWERS_POLL_MS = 10_000;
/** How often a live view asks for the chunks that arrived since its last read. */
export const LIVE_FEED_POLL_MS = 5_000;
/** How often it asks once the person has gone quiet: they may come back to the same tab. */
export const LIVE_FEED_QUIET_POLL_MS = 30_000;

/**
 * Who is in the app now: pages on screen whose last chunk arrived in the last fifteen
 * minutes, the active ones (a chunk in the last minute) first and the idle ones after,
 * each idle one with its `idleSeconds`. Polled while a component reads it, and paused
 * while the browser tab is hidden (React Query does not refetch on an interval in the
 * background unless asked to).
 */
export const useLiveViewers = (orgSlug: string, appSlug: string, environment: string) =>
  useQuery({
    queryKey: sessionInsightsKeys.replayLiveViewers(orgSlug, appSlug, environment),
    queryFn: () => AppReplaysService.live(orgSlug, appSlug, environment),
    enabled: !!orgSlug && !!appSlug,
    refetchInterval: LIVE_VIEWERS_POLL_MS,
    retry: false
  });

/**
 * One recording as it is being made: all of it on the first read, then every few
 * seconds only the chunks after the last one read (`?since_seq=`); every thirty once
 * the view calls the person `quiet`, never stopping while it is open.
 *
 * Each result is a **batch to append**, not a state to replace, so the cursor moves
 * inside the read itself, the moment the server answers: a second read can never ask
 * for chunks the first already returned. `watch` keys the feed to one viewing, so
 * opening the same recording again starts from its beginning rather than from a cached
 * batch of the middle of it.
 */
export const useLiveReplayFeed = (
  orgSlug: string,
  appSlug: string,
  recordingId: string,
  environment: string,
  { watch, quiet }: { watch: number; quiet: boolean }
) => {
  const cursor = useRef<number | null>(null);
  return useQuery({
    queryKey: sessionInsightsKeys.replayLiveFeed(orgSlug, appSlug, recordingId, environment, watch),
    queryFn: async () => {
      const batch = await AppReplaysService.get(orgSlug, appSlug, recordingId, environment, {
        sinceSeq: cursor.current,
        live: true
      });
      if (batch.lastSeq != null) cursor.current = batch.lastSeq;
      return batch;
    },
    enabled: !!orgSlug && !!appSlug && !!recordingId,
    refetchInterval: quiet ? LIVE_FEED_QUIET_POLL_MS : LIVE_FEED_POLL_MS,
    refetchOnWindowFocus: false,
    // Every batch is new data, even an empty one: the reader counts the quiet ones.
    structuralSharing: false,
    staleTime: 0,
    gcTime: 0,
    retry: false
  });
};
