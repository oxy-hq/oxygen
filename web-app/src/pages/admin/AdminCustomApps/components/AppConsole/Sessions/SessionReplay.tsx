import { InfoIcon } from "@phosphor-icons/react";
import { type ReactNode, useMemo, useState } from "react";
import type { ReplayRecording, ReplaySummary } from "@/services/api/appReplays";
import type { CustomApp } from "@/types/apps";
import { ConsolePanel } from "../../ConsolePanel";
import { Column, type Scope } from "../pages/layout";
import { DeleteRecordingsButton, DeleteRecordingsConfirm } from "./DeleteRecordings";
import { ReplayControls } from "./ReplayControls";
import { ReplayStage } from "./ReplayStage";
import { SessionAiSummary } from "./SessionAiSummary";
import { personLabel } from "./SessionList";
import { SessionMoments } from "./SessionMoments";
import {
  firstHref,
  formatClock,
  inferBasePath,
  markerPositions,
  notableMoments,
  screenKeysOf
} from "./timeline";
import { useReplayer } from "./useReplayer";
import { useVersionOf } from "./useVersionOf";

/**
 * A recording, played: the page as the person saw it with the console's own controls,
 * and beside it the moments worth jumping to. The player and the moments share one
 * clock, so a row clicked in the list moves the scrubber and the frame.
 */
export const SessionReplay = ({
  app,
  environment,
  recording,
  scope,
  onDeleted
}: {
  app: CustomApp;
  environment: string;
  recording: ReplayRecording;
  scope: Scope;
  onDeleted: () => void;
}) => {
  const [speed, setSpeed] = useState(1);
  const [skipInactive, setSkipInactive] = useState(true);
  const [confirming, setConfirming] = useState(false);
  const { replay, events } = recording;
  const player = useReplayer(events, { speed, skipInactive });
  const moments = useMemo(
    () =>
      notableMoments(
        events,
        inferBasePath(firstHref(events), replay.paths[0] ?? null),
        screenKeysOf(replay.paths)
      ),
    [events, replay.paths]
  );
  const markers = useMemo(() => markerPositions(moments, player.total), [moments, player.total]);
  const person = personLabel(replay);
  const version = useVersionOf(app.id)(replay.buildId);

  return (
    <PlayerColumns>
      <ConsolePanel
        id='session-player'
        title={person}
        scope={scope}
        info='The session rebuilt from its recording. Inputs are always masked, and text or elements the app marks are hidden in the browser, so they were never sent.'
        actions={
          replay.userId ? (
            <DeleteRecordingsButton onClick={() => setConfirming(true)} disabled={confirming} />
          ) : null
        }
      >
        <div className='flex flex-col gap-3' data-testid='admin-app-session-player'>
          {confirming ? (
            <DeleteRecordingsConfirm
              orgSlug={app.org_slug}
              appSlug={app.slug}
              userId={replay.userId}
              person={person}
              onCancel={() => setConfirming(false)}
              onDeleted={onDeleted}
            />
          ) : null}
          <ReplayNotes missingChunks={recording.missingChunks} truncated={recording.truncated} />
          <ReplayStage player={player} />
          <ReplayControls
            player={player}
            markers={markers}
            speed={speed}
            onSpeed={setSpeed}
            skipInactive={skipInactive}
            onSkipInactive={setSkipInactive}
          />
          <SessionFacts replay={replay} version={version} />
        </div>
      </ConsolePanel>
      <Column>
        <ConsolePanel
          id='session-moments'
          title='Moments'
          info='Screens reached, uncaught errors, failed requests, and rage clicks: three or more clicks each within a second and 32 px of the last. Click one to jump there.'
        >
          <SessionMoments moments={moments} current={player.current} onSeek={player.seek} />
        </ConsolePanel>
        <SessionAiSummary
          app={app}
          environment={environment}
          recordingId={replay.recordingId}
          onSeek={player.seek}
        />
      </Column>
    </PlayerColumns>
  );
};

/**
 * The player and the column beside it. The player takes what the side column leaves,
 * since the recorded page is what is being read; the moments and the summary keep a
 * reading width. Narrow, they stack.
 */
const PlayerColumns = ({ children }: { children: ReactNode }) => (
  <div className='@container' data-testid='admin-app-session-columns'>
    <div className='grid items-start gap-3 @4xl:grid-cols-[minmax(0,1fr)_22rem]'>{children}</div>
  </div>
);

/** What the recording is missing, said where it is played: a gap is a jump on screen. */
const ReplayNotes = ({
  missingChunks,
  truncated
}: {
  missingChunks: number;
  truncated: boolean;
}) => {
  const notes = [
    missingChunks > 0
      ? `${missingChunks.toLocaleString()} ${missingChunks === 1 ? "chunk" : "chunks"} missing: playback jumps across ${missingChunks === 1 ? "it" : "them"}.`
      : null,
    truncated
      ? "Recording truncated: it is longer than one read returns, so playback ends before the session did."
      : null
  ].filter((n): n is string => n !== null);
  if (notes.length === 0) return null;
  return (
    <div className='flex flex-col gap-1' data-testid='admin-app-session-notes'>
      {notes.map((note) => (
        <p key={note} className='flex items-start gap-1.5 bg-muted/40 px-3 py-2 text-xs'>
          <InfoIcon className='mt-0.5 size-3 shrink-0 text-muted-foreground' aria-hidden />
          {note}
        </p>
      ))}
    </div>
  );
};

/** The session's particulars in one line under the player. */
const SessionFacts = ({ replay, version }: { replay: ReplaySummary; version: string | null }) => (
  <p
    className='flex flex-wrap gap-x-1.5 text-muted-foreground text-xs'
    data-testid='admin-app-session-facts'
  >
    <span>Started {new Date(replay.startedAt).toLocaleString()}</span>
    <span>· {formatClock(replay.durationMs)}</span>
    {replay.viewportWidth > 0 ? <span>· {replay.viewportWidth} px wide</span> : null}
    {version ? (
      <span title={`build ${replay.buildId}`} data-testid='admin-app-session-version'>
        · version <span className='font-mono'>{version}</span>
      </span>
    ) : null}
    {replay.ip ? (
      <span data-testid='admin-app-session-ip'>
        · IP <span className='font-mono'>{replay.ip}</span>
      </span>
    ) : null}
    {replay.tags?.length ? (
      <span className='font-mono' data-testid='admin-app-session-tags'>
        · {replay.tags.join(" · ")}
      </span>
    ) : null}
    <span className='min-w-0 truncate' title={replay.userAgent}>
      · {replay.userAgent}
    </span>
  </p>
);
