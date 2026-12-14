import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { isAxiosError } from "axios";
import { toast } from "sonner";
import { AppReplaysService, type ReplayFilters } from "@/services/api/appReplays";
import { errMessage } from "../errMessage";
import { sessionInsightsKeys } from "./sessionInsightsKeys";

/** Sessions listed per read: enough for a month of a quiet app, and the newest of a busy one. */
export const REPLAY_LIST_LIMIT = 100;

const status = (error: unknown) => (isAxiosError(error) ? error.response?.status : undefined);

/** A 501: this deployment has no observability store, so nothing is recorded. */
export const isReplayStoreMissing = (error: unknown): boolean => status(error) === 501;

/** A 404 on one recording: it does not exist, or was deleted since the list was read. */
export const isReplayGone = (error: unknown): boolean => status(error) === 404;

/**
 * Recorded sessions of one app in one environment over the last `hours`, newest first.
 *
 * `retry: false`, as for the app's logs and client errors: a 501 (no observability
 * store) or a 403 is a state to render, not a transient failure to retry behind a
 * spinner.
 */
export const useAppReplays = (
  orgSlug: string,
  appSlug: string,
  { hours, environment, filters }: { hours: number; environment: string; filters?: ReplayFilters }
) => {
  const query = { hours, limit: REPLAY_LIST_LIMIT, environment, filters };
  return useQuery({
    queryKey: sessionInsightsKeys.replayList(orgSlug, appSlug, query),
    queryFn: () => AppReplaysService.list(orgSlug, appSlug, query),
    enabled: !!orgSlug && !!appSlug,
    staleTime: 15_000,
    retry: false
  });
};

/** What the session list over one window can be narrowed to: the filter pickers' options. */
export const useReplayFacets = (
  orgSlug: string,
  appSlug: string,
  query: { hours: number; environment: string }
) =>
  useQuery({
    queryKey: sessionInsightsKeys.replayFacets(orgSlug, appSlug, query),
    queryFn: () => AppReplaysService.facets(orgSlug, appSlug, query),
    enabled: !!orgSlug && !!appSlug,
    staleTime: 60_000,
    retry: false
  });

/**
 * One recording's events. They can run to megabytes, so a recording nobody is
 * watching is dropped from the cache after a minute rather than the default five.
 */
export const useAppReplay = (
  orgSlug: string,
  appSlug: string,
  recordingId: string,
  environment: string
) =>
  useQuery({
    queryKey: sessionInsightsKeys.replayRecording(orgSlug, appSlug, recordingId, environment),
    queryFn: () => AppReplaysService.get(orgSlug, appSlug, recordingId, environment),
    enabled: !!orgSlug && !!appSlug && !!recordingId,
    staleTime: 60_000,
    gcTime: 60_000,
    retry: false
  });

/**
 * Delete every recording of one viewer in this app (a privacy request), then re-read
 * everything built from recordings (`readsOfRecordings`), so the person leaves the people
 * filter, the forms and the heatmaps too. The server answers once the rows are gone.
 * Recording reads are dropped rather than refetched: each one now 404s.
 */
export const useDeleteViewerReplays = (orgSlug: string, appSlug: string) => {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (userId: string) => AppReplaysService.deleteForUser(orgSlug, appSlug, userId),
    onSuccess: ({ deletedChunks }) => {
      queryClient.removeQueries({
        queryKey: sessionInsightsKeys.replayRecordings(orgSlug, appSlug)
      });
      for (const queryKey of sessionInsightsKeys.readsOfRecordings(orgSlug, appSlug)) {
        queryClient.invalidateQueries({ queryKey });
      }
      toast.success(
        `Deleted ${deletedChunks.toLocaleString()} recording ${deletedChunks === 1 ? "chunk" : "chunks"}.`
      );
    },
    onError: (error) => {
      toast.error(errMessage(error, "Could not delete the recordings."));
    }
  });
};
