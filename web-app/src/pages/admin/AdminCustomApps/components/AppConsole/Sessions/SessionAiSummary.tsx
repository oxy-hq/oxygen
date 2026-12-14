import { SparkleIcon } from "@phosphor-icons/react";
import { Button } from "@/components/ui/shadcn/button";
import { Skeleton } from "@/components/ui/shadcn/skeleton";
import { cn } from "@/libs/shadcn/utils";
import type { InsightNote } from "@/services/api/appInsightsAi";
import type { CustomApp } from "@/types/apps";
import { ConsolePanel } from "../../ConsolePanel";
import { sessionBodyOf } from "./insightNotes";
import { NoteMeta, NoteNotWritten, WritingState } from "./NoteParts";
import { useInsightRequest } from "./useInsightRequest";

/**
 * What a model makes of this session: two or three sentences and timed notes on the
 * moments worth watching, each one a jump in the player. Nothing is sent to a model
 * until someone asks; a summary written before shows as soon as the session opens.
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
  const ai = useInsightRequest(app, environment, "session", recordingId);
  const note = ai.latest;
  const canAsk = !ai.writing && !ai.asking && note?.status !== "done";

  return (
    <ConsolePanel
      id='session-ai'
      title='AI summary'
      info='A model reads this session as a timeline of moments (screens, clicks, errors, failed requests) and says what happened and what to look at. Masked text was never recorded, so it never sees it.'
      actions={
        canAsk ? (
          <Button
            variant='outline'
            size='sm'
            className='h-7 gap-1.5 px-2 text-xs'
            onClick={() => ai.request({ kind: "session", recordingId })}
            data-testid='admin-app-session-ai-ask'
          >
            <SparkleIcon className='size-3' />
            {note ? "Try again" : "Summarize with AI"}
          </Button>
        ) : null
      }
    >
      <div className='flex flex-col gap-2' data-testid='admin-app-session-ai'>
        {ai.notes.isLoading ? <Skeleton className='h-12 w-full' /> : null}
        <WritingState writing={ai.writing} late={ai.late} onCheck={() => ai.notes.refetch()} />
        {note && !ai.writing ? <SessionNote note={note} onSeek={onSeek} /> : null}
        {!note && !ai.writing && !ai.late && !ai.notes.isLoading ? (
          <p className='text-muted-foreground text-xs'>No summary yet.</p>
        ) : null}
      </div>
    </ConsolePanel>
  );
};

const SessionNote = ({ note, onSeek }: { note: InsightNote; onSeek: (at: number) => void }) => {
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
      <NoteMeta note={note} />
    </>
  );
};
