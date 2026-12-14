import { PaperPlaneRightIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { Button } from "@/components/ui/shadcn/button";
import { Textarea } from "@/components/ui/shadcn/textarea";
import type { InsightNote } from "@/services/api/appInsightsAi";
import type { CustomApp } from "@/types/apps";
import { ConsolePanel } from "../../../ConsolePanel";
import type { Scope } from "../../pages/layout";
import { askBodyOf } from "../insightNotes";
import { NoteMeta, NoteNotWritten, WritingState } from "../NoteParts";
import { RecordingLink } from "../RecordingLink";
import { SegmentToggle } from "../SegmentToggle";
import { useInsightRequest } from "../useInsightRequest";
import { type ReplayWindow, WINDOWS, windowOf } from "../windows";

const MAX_QUESTION = 500;

/**
 * A question about a window of sessions, answered by a model from those sessions only,
 * with the ones that show the answer. One question at a time; asking another replaces
 * the answer on screen.
 */
export const AskPanel = ({
  app,
  environment,
  scope
}: {
  app: CustomApp;
  environment: string;
  scope: Scope;
}) => {
  const [draft, setDraft] = useState("");
  const [question, setQuestion] = useState<string | null>(null);
  const ask = useInsightRequest(app, environment, "ask");
  const [range, setRange] = useState<ReplayWindow>(WINDOWS[1]);
  const submit = () => {
    const q = draft.trim();
    if (!q) return;
    setQuestion(q);
    ask.request({ kind: "ask", hours: range.value, question: q });
  };

  return (
    <ConsolePanel
      id='insights-ask'
      title='Ask about these sessions'
      scope={scope}
      info={`Answered from the sessions of the last ${range.phrase} and their browser errors only. When they cannot answer it, the answer says so.`}
      actions={
        <SegmentToggle
          value={range.value}
          options={WINDOWS}
          onChange={(hours) => setRange(windowOf(hours))}
          label='Window'
          testId='admin-app-insights-ask-window'
        />
      }
    >
      <div className='flex flex-col gap-3' data-testid='admin-app-insights-ask'>
        <form
          className='flex flex-col gap-2'
          onSubmit={(e) => {
            e.preventDefault();
            submit();
          }}
        >
          <Textarea
            value={draft}
            onChange={(e) => setDraft(e.target.value)}
            maxLength={MAX_QUESTION}
            rows={2}
            placeholder='Where do people give up on the checklist?'
            aria-label='Question about these sessions'
            className='min-h-0 resize-y text-xs'
            data-testid='admin-app-insights-question'
          />
          <Button
            type='submit'
            variant='outline'
            size='sm'
            className='h-7 gap-1.5 self-end px-2 text-xs'
            disabled={!draft.trim() || ask.asking || ask.writing}
            data-testid='admin-app-insights-ask-submit'
          >
            <PaperPlaneRightIcon className='size-3' />
            Ask
          </Button>
        </form>
        {question ? (
          <p className='border-border/60 border-l-2 pl-2 text-muted-foreground text-xs'>
            {question}
          </p>
        ) : null}
        <WritingState writing={ask.writing} late={ask.late} onCheck={() => ask.notes.refetch()} />
        {ask.arrived ? <Answer app={app} note={ask.arrived} /> : null}
      </div>
    </ConsolePanel>
  );
};

const Answer = ({ app, note }: { app: CustomApp; note: InsightNote }) => {
  const body = note.status === "done" ? askBodyOf(note.body) : null;
  return (
    <div className='flex flex-col gap-2' data-testid='admin-app-insights-answer'>
      {body ? (
        <>
          <p className='whitespace-pre-wrap break-words text-xs leading-relaxed'>{body.answer}</p>
          {body.sessions.length > 0 ? (
            <span className='flex flex-wrap items-center gap-x-3 gap-y-1'>
              {body.sessions.map((id) => (
                <RecordingLink
                  key={id}
                  app={app}
                  recordingId={id}
                  testId='admin-app-insights-answer-cited'
                />
              ))}
            </span>
          ) : null}
        </>
      ) : (
        <NoteNotWritten
          note={
            note.status === "done"
              ? { ...note, status: "failed", body: { reason: "its answer could not be read" } }
              : note
          }
        />
      )}
      <NoteMeta note={note} />
    </div>
  );
};
