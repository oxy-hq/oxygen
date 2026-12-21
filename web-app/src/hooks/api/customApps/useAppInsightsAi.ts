import { useMutation, useQuery } from "@tanstack/react-query";
import { toast } from "sonner";
import {
  AppInsightsAiService,
  type InsightKind,
  type InsightNote,
  type InsightRequest
} from "@/services/api/appInsightsAi";
import { errMessage } from "../errMessage";
import { sessionInsightsKeys } from "./sessionInsightsKeys";

/** How often a note being written is looked for. */
export const INSIGHT_POLL_MS = 3_000;

/**
 * Notes of one kind, newest first: one key's (a recording's, a digest window's, a
 * question's), or with no key the latest of the kind; `hours`, the latest digests of that
 * window's length. `pollWhile` is asked after every read whether to read again: true
 * while a note is being written.
 */
export const useInsightNotes = (
  orgSlug: string,
  appSlug: string,
  {
    kind,
    key,
    environment,
    hours
  }: { kind: InsightKind; key?: string; environment: string; hours?: number },
  {
    pollWhile,
    enabled = true
  }: { pollWhile?: (notes: InsightNote[] | undefined) => boolean; enabled?: boolean } = {}
) =>
  useQuery({
    // The window goes after the shared key, so a delete's prefix invalidation still reaches it.
    queryKey: [
      ...sessionInsightsKeys.insightNotes(orgSlug, appSlug, kind, key ?? "", environment),
      hours ?? null
    ],
    queryFn: () =>
      AppInsightsAiService.notes(orgSlug, appSlug, {
        kind,
        key,
        environment,
        ...(hours ? { hours } : {})
      }),
    enabled: enabled && !!orgSlug && !!appSlug,
    refetchInterval: (query) => (pollWhile?.(query.state.data) ? INSIGHT_POLL_MS : false),
    staleTime: 30_000,
    retry: false
  });

/** Ask for a note to be written. The answer is the key to read it back by. */
export const useAskInsight = (orgSlug: string, appSlug: string, environment: string) =>
  useMutation({
    mutationFn: (request: InsightRequest) =>
      AppInsightsAiService.ask(orgSlug, appSlug, request, environment),
    onError: (error) => {
      toast.error(errMessage(error, "Could not ask for the insight."));
    }
  });
