import { SparkleIcon } from "@phosphor-icons/react";
import { useState } from "react";
import { Button } from "@/components/ui/shadcn/button";
import { useInsightNotes } from "@/hooks/api/customApps/useAppInsightsAi";
import { isReplayStoreMissing } from "@/hooks/api/customApps/useAppReplays";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import type { InsightNote } from "@/services/api/appInsightsAi";
import type { CustomApp } from "@/types/apps";
import { ConsolePanel } from "../../../ConsolePanel";
import type { Scope } from "../../pages/layout";
import { digestBodyOf, digestFor } from "../insightNotes";
import { NoteCoverage, NoteMeta, NoteNotWritten, WritingState } from "../NoteParts";
import { RecordingLink } from "../RecordingLink";
import { SegmentToggle } from "../SegmentToggle";
import { ReplayStoreMissing } from "../SessionsEmpty";
import { useInsightRequest } from "../useInsightRequest";
import { type ReplayWindow, WINDOWS, windowOf } from "../windows";

/**
 * The latest digest of the window picked: a model's read of a window of sessions, what
 * goes wrong for people and where, each finding with the sessions that show it. A new one
 * is written on request, over the window picked here. Only a digest of that window's
 * length is ever shown under the picker, and it names its window.
 */
export const DigestPanel = ({
  app,
  environment,
  scope
}: {
  app: CustomApp;
  environment: string;
  scope: Scope;
}) => {
  const [range, setRange] = useState<ReplayWindow>(WINDOWS[0]);
  const latest = useInsightNotes(app.org_slug, app.slug, {
    kind: "digest",
    environment,
    hours: range.value
  });
  const ask = useInsightRequest(app, environment, "digest");
  const shown = shownDigest(ask, latest.data, range.value);

  return (
    <ConsolePanel
      id='insights-digest'
      title='Digest'
      scope={scope}
      info='A model reads the newest 200 sessions of the window at most, one line each, with up to a week of browser errors (production keeps them), and says what goes wrong for people. Each digest says what it read. One digest is written per six hours; asking again in the same six hours shows that one.'
      actions={
        <>
          <SegmentToggle
            value={range.value}
            options={WINDOWS}
            onChange={(hours) => setRange(windowOf(hours))}
            label='Window'
            testId='admin-app-insights-window'
          />
          <Button
            variant='outline'
            size='sm'
            className='h-7 gap-1.5 px-2 text-xs'
            disabled={ask.asking || ask.writing}
            onClick={() => ask.request({ kind: "digest", hours: range.value })}
            data-testid='admin-app-insights-digest-ask'
          >
            <SparkleIcon className='size-3' />
            Write a new digest
          </Button>
        </>
      }
    >
      {isReplayStoreMissing(latest.error) ? (
        <div className='-m-3'>
          <ReplayStoreMissing />
        </div>
      ) : (
        <AdminAsync query={latest} noun='the latest digest' rows={2}>
          {() => (
            <div className='flex flex-col gap-3' data-testid='admin-app-insights-digest'>
              <WritingState
                writing={shown.writing}
                late={shown.late}
                repeated={ask.repeated && !!shown.arrived}
                onCheck={() => ask.notes.refetch()}
              />
              {shown.elsewhere ? (
                <p
                  className='text-muted-foreground text-xs'
                  data-testid='admin-app-insights-digest-elsewhere'
                >
                  A digest of the last {shown.elsewhere.phrase} is being written; pick{" "}
                  {shown.elsewhere.label} to see it.
                </p>
              ) : null}
              {shown.note ? (
                <DigestNote app={app} note={shown.note} />
              ) : shown.writing || shown.late ? null : (
                <p
                  className='text-muted-foreground text-xs'
                  data-testid='admin-app-insights-digest-none'
                >
                  No digest yet. Write one to have a model read the window&rsquo;s sessions.
                </p>
              )}
            </div>
          )}
        </AdminAsync>
      )}
    </ConsolePanel>
  );
};

/**
 * What the panel shows for the window picked: the digest asked for here while it is of that
 * window, else the newest stored one of it. An ask of another window is neither shown nor
 * waited on here; picking its window again shows it. While it is being written, `elsewhere`
 * names its window, which is why a new digest cannot be asked for meanwhile.
 */
function shownDigest(
  ask: ReturnType<typeof useInsightRequest>,
  stored: InsightNote[] | undefined,
  hours: number
) {
  const body = ask.asked?.body;
  const mine = body?.kind === "digest" && body.hours === hours;
  const arrived = mine ? ask.arrived : null;
  return {
    note: arrived ?? digestFor(stored, hours),
    arrived,
    writing: mine && ask.writing,
    late: mine && ask.late,
    elsewhere: !mine && body?.kind === "digest" && ask.writing ? windowOf(body.hours) : null
  };
}

const DigestNote = ({ app, note }: { app: CustomApp; note: InsightNote }) => {
  const body = note.status === "done" ? digestBodyOf(note.body) : null;
  if (!body) {
    return (
      <>
        <NoteNotWritten
          note={
            note.status === "done"
              ? { ...note, status: "failed", body: { reason: "its answer could not be read" } }
              : note
          }
        />
        <NoteMeta note={note} />
      </>
    );
  }
  return (
    <>
      <p className='font-medium text-sm' data-testid='admin-app-insights-digest-headline'>
        {body.headline}
      </p>
      {body.findings.length === 0 ? (
        <p className='text-muted-foreground text-xs'>Nothing went wrong worth a finding.</p>
      ) : (
        <ol className='-mx-3 border-border/60 border-y'>
          {body.findings.map((f, i) => (
            <li
              // biome-ignore lint/suspicious/noArrayIndexKey: a written note never reorders, and two findings may read alike
              key={i}
              className='flex flex-col gap-1 border-border/60 border-b px-3 py-2 text-xs last:border-b-0'
              data-testid='admin-app-insights-finding'
            >
              <span className='flex flex-wrap items-baseline gap-x-2'>
                <span className='font-medium'>{f.title}</span>
                {f.screen ? (
                  <span className='font-mono text-muted-foreground'>{f.screen}</span>
                ) : null}
              </span>
              {f.detail ? (
                <span className='whitespace-pre-wrap break-words text-muted-foreground'>
                  {f.detail}
                </span>
              ) : null}
              {f.sessions.length > 0 ? (
                <span className='flex flex-wrap items-center gap-x-3 gap-y-1'>
                  {f.sessions.map((id) => (
                    <RecordingLink
                      key={id}
                      app={app}
                      recordingId={id}
                      testId='admin-app-insights-cited'
                    />
                  ))}
                </span>
              ) : null}
            </li>
          ))}
        </ol>
      )}
      <NoteCoverage note={note} />
      <NoteMeta note={note} />
    </>
  );
};
