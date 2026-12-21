import { SparkleIcon } from "@phosphor-icons/react";
import { Button } from "@/components/ui/shadcn/button";
import { Skeleton } from "@/components/ui/shadcn/skeleton";
import { useAppReplay } from "@/hooks/api/customApps/useAppReplays";
import { cn } from "@/libs/shadcn/utils";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import type { InsightNote } from "@/services/api/appInsightsAi";
import type { CustomApp } from "@/types/apps";
import { ConsolePanel } from "../../ConsolePanel";
import { extentLine, extentOf, sessionBodyOf, summarizeAgain } from "./insightNotes";
import { NoteMeta, NoteNotWritten, WritingState } from "./NoteParts";
import { useInsightRequest } from "./useInsightRequest";

/**
 * What a model makes of this session: two or three sentences and timed notes on the
 * moments worth watching, each one a jump in the player. Nothing is sent to a model
 * until someone asks; a summary written before shows as soon as the session opens, with
 * how much of the session it read.
 */
export const SessionAiSummary = ({
  app,
  environment,
  recordingId,
  onSeek
}: {
  app: CustomApp;
  environment: string;
  recordingId: string;
  onSeek: (at: number) => void;
}) => {
  const state = useSessionNoteState(app, environment, recordingId);

  return (
    <ConsolePanel
      id='session-ai'
      title='AI summary'
      info='A model reads this session as a timeline of moments (screens, clicks, errors, failed requests) and says what happened and what to look at. Masked text was never recorded, so it never sees it. A summary says how much of the session it read; once the session has grown by a quarter or by five minutes, or has ended with more, it can be written again.'
      actions={
        state.canAsk ? (
          <Button
            variant='outline'
            size='sm'
            className='h-7 gap-1.5 px-2 text-xs'
            onClick={state.ask}
            data-testid='admin-app-session-ai-ask'
          >
            <SparkleIcon className='size-3' />
            {state.askLabel}
          </Button>
        ) : null
      }
    >
      <div className='flex flex-col gap-2' data-testid='admin-app-session-ai'>
        <AdminAsync
          query={state.ai.notes}
          noun='the summary'
          skeleton={<Skeleton className='h-12 w-full' />}
        >
          {() => <SummaryBody state={state} onSeek={onSeek} />}
        </AdminAsync>
      </div>
    </ConsolePanel>
  );
};

type SessionNoteState = ReturnType<typeof useSessionNoteState>;

/** What the ask button says: a first summary, a new one of a grown recording, or a retry. */
const askLabelOf = (note: InsightNote | null): string => {
  if (!note) return "Summarize with AI";
  return note.status === "done" ? "Summarize again" : "Try again";
};

/**
 * The session's note and what may be done about it. Nothing is offered until the notes
 * have been read: a read that failed, or has not answered yet, is not "no summary". A
 * written summary is offered again only once the recording has outgrown it
 * (`summarizeAgain`), judged against the recording the player already holds.
 */
function useSessionNoteState(app: CustomApp, environment: string, recordingId: string) {
  const ai = useInsightRequest(app, environment, "session", recordingId);
  const recording = useAppReplay(app.org_slug, app.slug, recordingId, environment);
  const note = ai.latest;
  const extent = note?.status === "done" ? extentOf(note.body) : null;
  const now = recording.data?.replay ?? null;
  const settled = ai.notes.isSuccess && !ai.writing && !ai.asking;
  return {
    ai,
    note,
    extent,
    now,
    canAsk: settled && (note?.status !== "done" || summarizeAgain(extent, now, Date.now())),
    askLabel: askLabelOf(note),
    ask: () => ai.request({ kind: "session", recordingId })
  };
}

/** The note, or where it stands once the notes are read: being written, late, or none yet. */
const SummaryBody = ({
  state,
  onSeek
}: {
  state: SessionNoteState;
  onSeek: (at: number) => void;
}) => {
  const { ai, note } = state;
  return (
    <>
      <WritingState writing={ai.writing} late={ai.late} onCheck={() => ai.notes.refetch()} />
      {note && !ai.writing ? <SessionNote note={note} state={state} onSeek={onSeek} /> : null}
      {!note && !ai.writing && !ai.late ? (
        <p className='text-muted-foreground text-xs'>No summary yet.</p>
      ) : null}
    </>
  );
};

const SessionNote = ({
  note,
  state,
  onSeek
}: {
  note: InsightNote;
  state: Pick<SessionNoteState, "extent" | "now">;
  onSeek: (at: number) => void;
}) => {
  if (note.status !== "done") return <NoteNotWritten note={note} />;
  const body = sessionBodyOf(note.body);
  if (!body) {
    return (
      <NoteNotWritten
        note={{ ...note, status: "failed", body: { reason: "its answer could not be read" } }}
      />
    );
  }
  return (
    <>
      <p className='text-xs leading-relaxed' data-testid='admin-app-session-ai-summary'>
        {body.summary}
      </p>
      {body.notes.length > 0 ? (
        <ol className='-mx-3 border-border/60 border-y'>
          {body.notes.map((n, i) => (
            <li
              // biome-ignore lint/suspicious/noArrayIndexKey: a written note never reorders, and two notes may share a time
              key={i}
              className='border-border/60 border-b last:border-b-0'
            >
              <button
                type='button'
                disabled={n.atMs === null}
                onClick={() => n.atMs !== null && onSeek(n.atMs)}
                className={cn(
                  "flex w-full items-start gap-2 px-3 py-1.5 text-left text-xs transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring focus-visible:ring-inset",
                  n.atMs !== null && "hover:bg-muted/40"
                )}
                data-testid='admin-app-session-ai-note'
              >
                <span className='min-w-9 shrink-0 font-mono text-muted-foreground tabular-nums'>
                  {n.at || "—"}
                </span>
                <span className='min-w-0 whitespace-pre-wrap break-words'>{n.note}</span>
              </button>
            </li>
          ))}
        </ol>
      ) : null}
      <p className='text-[11px] text-muted-foreground' data-testid='admin-app-session-ai-extent'>
        {extentLine(state.extent, state.now)}
      </p>
      <NoteMeta note={note} />
    </>
  );
};
