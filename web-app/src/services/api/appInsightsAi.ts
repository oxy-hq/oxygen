import { appSlugPath } from "./appReplays";
import { apiClient } from "./axios";
import { environmentParams } from "./customApps";

/**
 * Insights a model writes about a custom app's recorded sessions
 * (`crates/custom-apps/api-serve/src/insights_ai/routes.rs`): notes on one session, a digest
 * of a window, or an answer to a question. Asking queues the work (202); the note is
 * read back by its key once written.
 */

export type InsightKind = "session" | "digest" | "ask";

/** Asking again for a subject whose note failed puts its run back on the queue; the
 *  server queues nothing while that run is still on its way, or once a note is done. */
export type InsightRequest =
  | { kind: "session"; recordingId: string }
  | { kind: "digest"; hours: number }
  | { kind: "ask"; hours: number; question: string };

export interface InsightQueued {
  /** False when nothing new was queued (the same request is on its way, or its note is
   *  written): read it back all the same. */
  queued: boolean;
  kind: InsightKind;
  /** What the note is keyed by: the recording id, the digest's window, or the question's id. */
  key: string;
}

/**
 * One written note. `body` is the model's answer as stored, by kind and status:
 * session `{ summary, notes: [{ at, note }], extent }`, digest `{ headline, findings,
 * coverage }`, ask `{ answer, sessions, coverage }`, and `{ reason }` when it failed or
 * was skipped. `extent` (`{ chunks, durationMs }`) is how much of the recording a summary
 * read; `coverage` (`{ sessionsRead, capped, oldestMs, errorsHours }`) what a digest or an
 * answer was drawn from. Either is absent from a note written before it was kept, which
 * means unknown. Read it through `insightNotes.ts`, which does not trust its shape.
 */
export interface InsightNote {
  kind: InsightKind;
  key: string;
  createdAt: string;
  model: string;
  status: "done" | "failed" | "skipped";
  body: unknown;
}

export const AppInsightsAiService = {
  async ask(
    orgSlug: string,
    appSlug: string,
    request: InsightRequest,
    environment: string
  ): Promise<InsightQueued> {
    const response = await apiClient.post<InsightQueued>(
      `${appSlugPath(orgSlug, appSlug)}/insights/ai`,
      { ...request, ...environmentParams(environment) }
    );
    return response.data;
  },

  /**
   * Notes of one kind, newest first; with no `key`, the latest of that kind. `hours`
   * narrows digests to one window's length on the server, before it takes the newest
   * `limit`: the sweep writes a 24-hour digest every six hours, and they would crowd a
   * 30-day one out of the newest ten.
   */
  async notes(
    orgSlug: string,
    appSlug: string,
    query: {
      kind: InsightKind;
      key?: string;
      environment: string;
      limit?: number;
      hours?: number;
    }
  ): Promise<InsightNote[]> {
    const response = await apiClient.get<{ notes: InsightNote[] }>(
      `${appSlugPath(orgSlug, appSlug)}/insights/ai`,
      {
        params: {
          kind: query.kind,
          ...(query.key ? { key: query.key } : {}),
          ...(query.limit ? { limit: query.limit } : {}),
          ...(query.hours ? { hours: query.hours } : {}),
          ...environmentParams(query.environment)
        }
      }
    );
    return response.data.notes;
  }
};
