import { InfoIcon } from "@phosphor-icons/react";
import { lazy, Suspense, useState } from "react";
import { Skeleton } from "@/components/ui/shadcn/skeleton";
import {
  isReplayStoreMissing,
  REPLAY_LIST_LIMIT,
  useAppReplays,
  useReplayFacets
} from "@/hooks/api/customApps/useAppReplays";
import { AdminAsync } from "@/pages/admin/components/AdminAsync";
import {
  NO_REPLAY_FILTERS,
  type ReplayFilters,
  type ReplaySummary
} from "@/services/api/appReplays";
import type { CustomApp } from "@/types/apps";
import { environmentLabel } from "../../AppDetail/components/Secrets/environmentLabel";
import { ConsolePanel } from "../../ConsolePanel";
import { ConsoleToggle } from "../ConsoleToggle";
import type { Scope } from "../pages/layout";
import type { VersionOf } from "./buildVersion";
import { RecordingFilters } from "./RecordingFilters";
import { RECORDING_ORDERS, type RecordingOrder, shownRecordings } from "./recordingsView";
import { SegmentToggle } from "./SegmentToggle";
import { SessionDialog } from "./SessionDialog";
import { SessionList } from "./SessionList";
import { NoSessions, ReplayStoreMissing } from "./SessionsEmpty";
import { useVersionOf } from "./useVersionOf";
import { type ReplayWindow, WINDOWS, windowOf } from "./windows";

// The player carries rrweb (~500 KB). Most visits to the console never open a session,
// so it loads with the first one opened, not with the console.
const SessionDetail = lazy(() =>
  import("./SessionDetail").then((m) => ({ default: m.SessionDetail }))
);

/** The window, the problems filter and the order picked, the list read for them, and
 *  the app version each session ran. */
function useRecordingsView(app: Pick<CustomApp, "id" | "org_slug" | "slug">, environment: string) {
  const [range, setRange] = useState<ReplayWindow>(WINDOWS[1]);
  const [problemsOnly, setProblemsOnly] = useState(false);
  const [order, setOrder] = useState<RecordingOrder>("newest");
  const [filters, setFilters] = useState<ReplayFilters>(NO_REPLAY_FILTERS);
  const scope = { hours: range.value, environment };
  const list = useAppReplays(app.org_slug, app.slug, {
    ...scope,
    filters,
    problems: problemsOnly
  });
  const facets = useReplayFacets(app.org_slug, app.slug, scope);
  const versionOf = useVersionOf(app.id);
  return {
    range,
    setRange,
    problemsOnly,
    setProblemsOnly,
    order,
    setOrder,
    filters,
    setFilters,
    list,
    facets,
    versionOf
  };
}

type View = ReturnType<typeof useRecordingsView>;

/**
 * What was recorded: one row per session, and the player for the one picked, in a
 * dialog over the page. The pick is the page's `?recording=`, so a link from Feedback
 * or an AI digest opens it here, and closing the dialog clears it.
 */
export const RecordingsTab = ({
  app,
  environment,
  scope,
  recording,
  onSelect
}: {
  app: CustomApp;
  environment: string;
  scope: Scope;
  recording: string | null;
  onSelect: (recordingId: string | null) => void;
}) => {
  const view = useRecordingsView(app, environment);
  return (
    <div className='flex flex-col gap-3' data-testid='admin-app-sessions-recordings'>
      <ConsolePanel
        id='sessions'
        title='Sessions'
        scope={scope}
        info='Each visit to the app, recorded in the browser of whoever used it. Rage clicks, errors, failed requests and dead clicks are counted from the recording itself; "worth watching first" ranks by them, rage clicks heaviest.'
        actions={<RecordingsPickers view={view} />}
      >
        <div className='-m-3'>
          {view.facets.data ? (
            <RecordingFilters
              facets={view.facets.data}
              value={view.filters}
              onChange={view.setFilters}
              versionOf={view.versionOf}
            />
          ) : null}
          <RecordingsBody
            view={view}
            environment={environment}
            recording={recording}
            onSelect={onSelect}
          />
        </div>
      </ConsolePanel>
      <SessionDialog
        open={recording !== null}
        title='Session recording'
        description='The session played back, with its moments and AI summary beside it.'
        onClose={() => onSelect(null)}
        testId='admin-app-session-dialog'
      >
        {recording ? (
          <Suspense fallback={<Skeleton className='h-96 w-full' />}>
            <SessionDetail
              key={recording}
              app={app}
              environment={environment}
              scope={scope}
              recordingId={recording}
              onDeleted={() => onSelect(null)}
            />
          </Suspense>
        ) : null}
      </SessionDialog>
    </div>
  );
};

/** The problems filter, the order and the window, in the panel's header. */
const RecordingsPickers = ({ view }: { view: View }) => (
  <>
    <ConsoleToggle
      pressed={view.problemsOnly}
      onChange={view.setProblemsOnly}
      title='Only sessions with a rage click, an error, a failed request or a dead click'
      testId='admin-app-sessions-filter-problems'
    >
      With problems
    </ConsoleToggle>
    <SegmentToggle
      value={view.order}
      options={RECORDING_ORDERS}
      onChange={view.setOrder}
      label='Order'
      testId='admin-app-sessions-order'
    />
    <SegmentToggle
      value={view.range.value}
      options={WINDOWS}
      onChange={(hours) => view.setRange(windowOf(hours))}
      label='Window'
      testId='admin-app-sessions-window'
    />
  </>
);

/** The list, or why there is none: no store, or nothing recorded in the window. */
const RecordingsBody = ({
  view,
  environment,
  recording,
  onSelect
}: {
  view: View;
  environment: string;
  recording: string | null;
  onSelect: (recordingId: string | null) => void;
}) =>
  isReplayStoreMissing(view.list.error) ? (
    <ReplayStoreMissing />
  ) : (
    <AdminAsync
      query={view.list}
      noun="this app's sessions"
      rows={4}
      className='m-3'
      isEmpty={(data) => data.replays.length === 0 && !view.list.isPlaceholderData}
      empty={<RecordingsEmpty view={view} environment={environment} />}
    >
      {(data) => (
        <SessionsBody
          replays={shownRecordings(data.replays, {
            problemsOnly: view.problemsOnly,
            order: view.order
          })}
          looking={view.list.isPlaceholderData}
          capped={data.replays.length >= REPLAY_LIST_LIMIT}
          problemsOnly={view.problemsOnly}
          windowPhrase={view.range.phrase}
          selected={recording}
          onSelect={(replay) => onSelect(replay.recordingId)}
          versionOf={view.versionOf}
        />
      )}
    </AdminAsync>
  );

/** Why the server's list is empty: the filters matched nothing, no session had a
 *  problem (the server narrows before it caps, so that holds for the whole window),
 *  or nothing was recorded. */
const RecordingsEmpty = ({ view, environment }: { view: View; environment: string }) => {
  if (Object.values(view.filters).some(Boolean)) {
    return (
      <p
        className='px-3 py-4 text-muted-foreground text-xs'
        data-testid='admin-app-sessions-filtered-none'
      >
        No session {view.problemsOnly ? "with problems " : ""}in the last {view.range.phrase}{" "}
        matches these filters.
      </p>
    );
  }
  if (view.problemsOnly) return <NoProblems windowPhrase={view.range.phrase} capped={false} />;
  return (
    <NoSessions
      where={environmentLabel(environment).toLowerCase()}
      windowPhrase={view.range.phrase}
    />
  );
};

/** No session with a problem. When the list the page narrowed is capped (a server
 *  from before `problems`, which sends the whole list), only its newest sessions were
 *  looked at, and the sentence says so. */
const NoProblems = ({ windowPhrase, capped }: { windowPhrase: string; capped: boolean }) => (
  <p
    className='px-3 py-4 text-muted-foreground text-xs'
    data-testid='admin-app-sessions-filtered-empty'
  >
    {capped
      ? `None of the newest ${REPLAY_LIST_LIMIT} sessions in the last ${windowPhrase} had`
      : `No session in the last ${windowPhrase} had`}{" "}
    a rage click, an error, a failed request or a dead click.
  </p>
);

const NOTE_CLASS =
  "flex items-start gap-1.5 border-border/60 border-t bg-muted/40 px-3 py-2 text-xs";

/**
 * The list as narrowed and ordered, and a note when the read was capped. While the
 * server's list of sessions with problems is on its way (`looking`), the whole list's
 * rows with a problem stand in for it: nothing is said of either list's cap or of an
 * empty result, only that the page is still looking.
 */
const SessionsBody = ({
  replays,
  looking,
  capped,
  problemsOnly,
  windowPhrase,
  selected,
  onSelect,
  versionOf
}: {
  replays: ReplaySummary[];
  looking: boolean;
  capped: boolean;
  problemsOnly: boolean;
  windowPhrase: string;
  selected: string | null;
  onSelect: (replay: ReplaySummary) => void;
  versionOf: VersionOf;
}) => (
  <>
    {replays.length > 0 ? (
      <SessionList
        replays={replays}
        selected={selected}
        onSelect={onSelect}
        versionOf={versionOf}
      />
    ) : looking ? null : (
      <NoProblems windowPhrase={windowPhrase} capped={capped} />
    )}
    {looking ? (
      <p className={NOTE_CLASS} data-testid='admin-app-sessions-looking'>
        <InfoIcon className='mt-0.5 size-3 shrink-0 text-muted-foreground' aria-hidden />
        Looking further back for sessions with problems…
      </p>
    ) : capped ? (
      <p className={NOTE_CLASS} data-testid='admin-app-sessions-capped'>
        <InfoIcon className='mt-0.5 size-3 shrink-0 text-muted-foreground' aria-hidden />
        Listing the newest {REPLAY_LIST_LIMIT} sessions {problemsOnly ? "with problems " : ""}in
        this window.
      </p>
    ) : null}
  </>
);
