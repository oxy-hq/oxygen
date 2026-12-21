import { PaperPlaneRightIcon, WarningIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { Button } from "@/components/ui/shadcn/button";
import { Textarea } from "@/components/ui/shadcn/textarea";
import { errMessage } from "@/hooks/api/errMessage";
import { cn } from "@/libs/shadcn/utils";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import type { InsightNote, InsightRequest } from "@/services/api/appInsightsAi";
import type { CustomApp } from "@/types/apps";
import { ConsolePanel } from "../../../ConsolePanel";
import type { Scope } from "../../pages/layout";
import { askBodyOf } from "../insightNotes";
import { NoteCoverage, NoteMeta, NoteNotWritten, WritingState } from "../NoteParts";
import { RecordingLink } from "../RecordingLink";
import { SegmentToggle } from "../SegmentToggle";
import { useInsightRequest } from "../useInsightRequest";
import { type ReplayWindow, WINDOWS, windowOf } from "../windows";

const MAX_QUESTION = 500;

/**
 * A question about a window of sessions, answered by a model from those sessions only,
 * with the ones that show the answer. One question at a time; asking another replaces
 * the answer on screen once the server has taken it. A question that could not be sent
 * says so and leaves the answer on screen under the question it answers.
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
  const ask = useInsightRequest(app, environment, "ask");
  const [range, setRange] = useState<ReplayWindow>(WINDOWS[1]);
  const submit = () => {
    const q = draft.trim();
    if (!q) return;
    ask.request({ kind: "ask", hours: range.value, question: q });
  };

  return (
    <ConsolePanel
      id='insights-ask'
      title='Ask about these sessions'
      scope={scope}
      info={`Answered only from the newest 200 sessions of the last ${range.phrase} (at most) and up to a week of their browser errors (production keeps them). When they cannot answer it, the answer says so; each answer says what it read.`}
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
        <AskResult app={app} ask={ask} />
      </div>
    </ConsolePanel>
  );
};

type InsightRequestState = ReturnType<typeof useInsightRequest>;

/** The question of an ask, or nothing for another kind of request. */
const questionOf = (body: InsightRequest | undefined): string | null =>
  body?.kind === "ask" ? body.question : null;

/**
 * The question the server took, where its answer stands, and the answer once written;
 * above them, a question that could not be sent.
 */
const AskResult = ({ app, ask }: { app: CustomApp; ask: InsightRequestState }) => {
  const question = questionOf(ask.asked?.body);
  return (
    <>
      {ask.failed ? <AskFailed failed={ask.failed} /> : null}
      <AskedQuestion question={question} />
      <WritingState writing={ask.writing} late={ask.late} onCheck={() => ask.notes.refetch()} />
      {ask.arrived ? <Answer app={app} note={ask.arrived} /> : null}
    </>
  );
};

/** A question that could not be sent, and the server's reason. */
const AskFailed = ({ failed }: { failed: NonNullable<InsightRequestState["failed"]> }) => (
  <p
    className={cn(
      "flex items-start gap-1.5 border border-status-error/30 px-3 py-2 text-xs",
      ADMIN_TONE.danger.bg
    )}
    data-testid='admin-app-insights-ask-failed'
  >
    <WarningIcon className={cn("mt-0.5 size-3 shrink-0", ADMIN_TONE.danger.text)} aria-hidden />
    Could not ask &ldquo;{questionOf(failed.body)}&rdquo;:{" "}
    {errMessage(failed.error, "the request failed")}
  </p>
);

/** The question the answer below it answers. */
const AskedQuestion = ({ question }: { question: string | null }) =>
  question ? (
    <p className='border-border/60 border-l-2 pl-2 text-muted-foreground text-xs'>{question}</p>
  ) : null;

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
      <NoteCoverage note={note} />
      <NoteMeta note={note} />
    </div>
  );
};
