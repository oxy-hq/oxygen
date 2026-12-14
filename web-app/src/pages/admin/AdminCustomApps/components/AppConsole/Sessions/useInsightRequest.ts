import { useEffect, useState } from "react";
import { useAskInsight, useInsightNotes } from "@/hooks/api/customApps/useAppInsightsAi";
import type { InsightKind, InsightNote, InsightRequest } from "@/services/api/appInsightsAi";
import type { CustomApp } from "@/types/apps";
import { arrivedNote } from "./insightNotes";

/** How long a note is waited for before the page says it is still being written. */
export const WRITE_WAIT_MS = 120_000;

type Asked = { key: string; notBefore: string | null; at: number; queued: boolean };

/**
 * Ask for a note, then read its key every few seconds until it is written or two
 * minutes pass. `key` is the subject's own key when it has one before asking (a
 * recording's id), so its existing note shows without asking and a new one is told
 * from it; a digest or a question is keyed by the server's answer to the ask.
 */
export function useInsightRequest(
  app: Pick<CustomApp, "org_slug" | "slug">,
  environment: string,
  kind: InsightKind,
  key?: string
) {
  const [asked, setAsked] = useState<Asked | null>(null);
  const [timedOut, setTimedOut] = useState(false);
  const watching = asked?.key ?? key;
  const ask = useAskInsight(app.org_slug, app.slug, environment);
  const notes = useInsightNotes(
    app.org_slug,
    app.slug,
    { kind, key: watching, environment },
    {
      enabled: !!watching,
      pollWhile: (data) => !!asked && !timedOut && !arrivedNote(data, asked.notBefore)
    }
  );
  const arrived = asked ? arrivedNote(notes.data, asked.notBefore) : null;
  const waiting = !!asked && !arrived;

  useEffect(() => {
    if (!asked || arrived) return;
    const timer = window.setTimeout(
      () => setTimedOut(true),
      Math.max(0, WRITE_WAIT_MS - (Date.now() - asked.at))
    );
    return () => window.clearTimeout(timer);
  }, [asked, arrived]);

  const request = (body: InsightRequest) => {
    const notBefore = key ? (notes.data?.[0]?.createdAt ?? null) : null;
    ask.mutate(body, {
      onSuccess: (q) => {
        setTimedOut(false);
        setAsked({ key: q.key, notBefore, at: Date.now(), queued: q.queued });
      }
    });
  };

  return {
    notes,
    /** The newest note under the watched key: the subject's own, or the one just written. */
    latest: (notes.data?.[0] ?? null) as InsightNote | null,
    request,
    asking: ask.isPending,
    /** Asked, not written yet, and still worth waiting for. */
    writing: waiting && !timedOut,
    /** Asked two minutes ago and still not written. */
    late: waiting && timedOut,
    /** The ask found the same request already made: what shows is that one. */
    repeated: !!asked && !asked.queued,
    arrived
  };
}
