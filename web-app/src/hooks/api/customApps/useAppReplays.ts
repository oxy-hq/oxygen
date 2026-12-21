import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { isAxiosError } from "axios";
import { toast } from "sonner";
import {
  AppReplaysService,
  type ReplayDeletion,
  type ReplayFilters
} from "@/services/api/appReplays";
import { errMessage } from "../errMessage";
import { sessionInsightsKeys } from "./sessionInsightsKeys";

/** Sessions listed per read: enough for a month of a quiet app, and the newest of a busy one. */
export const REPLAY_LIST_LIMIT = 100;

const status = (error: unknown) => (isAxiosError(error) ? error.response?.status : undefined);

/** A 501: this deployment has no observability store, so nothing is recorded. */
export const isReplayStoreMissing = (error: unknown): boolean => status(error) === 501;

/** A 404 on one recording: it does not exist, or was deleted since the list was read. */
export const isReplayGone = (error: unknown): boolean => status(error) === 404;

/** The query a list key names, and the rest of the key with `problems` left out. */
function splitKey(key: readonly unknown[]) {
  const { problems, ...query } = (key.at(-1) ?? {}) as Record<string, unknown>;
  return { problems: Boolean(problems), rest: JSON.stringify([...key.slice(0, -1), query]) };
}

/** `to` narrows `from` to its sessions with problems, and is otherwise the same list. */
export function narrowsToProblems(from: readonly unknown[], to: readonly unknown[]): boolean {
  const a = splitKey(from);
  const b = splitKey(to);
  return !a.problems && b.problems && a.rest === b.rest;
}

/**
 * Recorded sessions of one app in one environment over the last `hours`, newest first;
 * with `problems`, only those with a rage click, an error, a failed request or a dead
 * click, narrowed by the server before it caps the list.
 *
 * `retry: false`, as for the app's logs and client errors: a 501 (no observability
 * store) or a 403 is a state to render, not a transient failure to retry behind a
 * spinner. Turning `problems` on keeps the whole list read so far on screen until the
 * narrowed one comes (`isPlaceholderData`; the page narrows it at once and says it is
 * still looking). Turning it off, or any other change, is another list: a list of
 * sessions with problems never stands in for the whole one.
 */
export const useAppReplays = (
  orgSlug: string,
  appSlug: string,
  {
    hours,
    environment,
    filters,
    problems = false
  }: { hours: number; environment: string; filters?: ReplayFilters; problems?: boolean }
) => {
  const query = { hours, limit: REPLAY_LIST_LIMIT, environment, filters, problems };
  const queryKey = sessionInsightsKeys.replayList(orgSlug, appSlug, query);
  return useQuery({
    queryKey,
    queryFn: () => AppReplaysService.list(orgSlug, appSlug, query),
    enabled: !!orgSlug && !!appSlug,
    staleTime: 15_000,
    retry: false,
    placeholderData: (previous, previousQuery) =>
      previousQuery && narrowsToProblems(previousQuery.queryKey, queryKey) ? previous : undefined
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
 * Not read again when the window gets focus back: a recording still in progress would
 * come back longer, and the player rebuilt from it would start over at 0:00.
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
    refetchOnWindowFocus: false,
    retry: false
  });

/** What a delete did, as a toast: one that left the index clearing says so. */
function deletedToast({ deletedChunks, pending, note }: ReplayDeletion) {
  const done = `Deleted ${deletedChunks.toLocaleString()} recording ${deletedChunks === 1 ? "chunk" : "chunks"}.`;
  if (!pending) {
    toast.success(done);
    return;
  }
  toast.success(done, {
    description: note || "Their index is still being cleared; that finishes in the background."
  });
}

/**
 * Delete every recording of one viewer in this app (a privacy request), then re-read
 * everything built from recordings (`readsOfRecordings`), so the person leaves the people
 * filter, the forms and the heatmaps too. The server answers once the recordings are
 * gone; a 202 (`pending`) when their index is still being cleared in the background.
 * Recording reads are dropped rather than refetched: each one now 404s.
 */
export const useDeleteViewerReplays = (orgSlug: string, appSlug: string) => {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (userId: string) => AppReplaysService.deleteForUser(orgSlug, appSlug, userId),
    onSuccess: (deletion) => {
      queryClient.removeQueries({
        queryKey: sessionInsightsKeys.replayRecordings(orgSlug, appSlug)
      });
      for (const queryKey of sessionInsightsKeys.readsOfRecordings(orgSlug, appSlug)) {
        queryClient.invalidateQueries({ queryKey });
      }
      deletedToast(deletion);
    },
    onError: (error) => {
      toast.error(errMessage(error, "Could not delete the recordings."));
    }
  });
};
