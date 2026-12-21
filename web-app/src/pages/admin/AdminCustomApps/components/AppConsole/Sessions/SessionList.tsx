import { cn } from "@/libs/shadcn/utils";
import type { ReplaySummary } from "@/services/api/appReplays";
import { relativeTime } from "../../AppDetail/components/Activity/relativeTime";
import type { VersionOf } from "./buildVersion";
import { ProblemBadges } from "./ProblemBadges";
import { formatClock } from "./timeline";

type Person = Pick<ReplaySummary, "userEmail" | "userId" | "userName">;

/** Who the session was, as the list and the player title it: their email, else the name
 *  on their account (a frontline PIN worker has no mailbox), else the start of their id. */
export const personLabel = (replay: Person): string =>
  replay.userEmail || replay.userName || `No email · ${replay.userId.slice(0, 8)}`;

/** The time the app was on screen: the span less any time in a hidden tab, when the
 *  server measured it (`activeMs`). */
export const activeTime = (replay: Pick<ReplaySummary, "durationMs" | "activeMs">): number =>
  replay.activeMs ?? replay.durationMs;

/** What the length of a session counts, on hover. */
export const ACTIVE_TIME_HINT = "Time the app was on screen; time in a hidden tab is left out.";

/** The first screen, mono, and how many the session reached in all. A column only where
 *  the list has room: below it, the cell is absent rather than squeezed. */
const Screens = ({ paths }: { paths: string[] }) => (
  <span className='@2xl:block hidden min-w-0 truncate' title={paths.join(" → ")}>
    {paths.length === 0 ? (
      <span className='text-muted-foreground'>—</span>
    ) : (
      <>
        <span className='font-mono'>{paths[0]}</span>
        {paths.length > 1 ? (
          <span className='text-muted-foreground'> · {paths.length} screens</span>
        ) : null}
      </>
    )}
  </span>
);

/**
 * One row per recorded session, newest first: when, who, how long, which version of
 * the app, where they went, and what went wrong. One grid; the heading and every row
 * are subgrids of it, so the columns line up down the list (`pages/admin/CLAUDE.md`).
 * Selecting a row opens its player.
 */
export const SessionList = ({
  replays,
  selected,
  onSelect,
  versionOf
}: {
  replays: ReplaySummary[];
  selected: string | null;
  onSelect: (replay: ReplaySummary) => void;
  versionOf: VersionOf;
}) => (
  <div className='@container max-h-80 overflow-y-auto'>
    <div
      className='grid @2xl:grid-cols-[auto_minmax(0,1.4fr)_auto_minmax(0,11rem)_minmax(0,1fr)_auto] @lg:grid-cols-[auto_minmax(0,1fr)_auto_minmax(0,11rem)_auto] grid-cols-[auto_minmax(0,1fr)_auto_auto] gap-x-4'
      data-testid='admin-app-sessions-list'
    >
      <div className='sticky top-0 z-10 col-span-full grid grid-cols-subgrid border-border/60 border-b bg-card px-3 py-1.5 text-[10px] text-muted-foreground uppercase tracking-[0.16em]'>
        <span>Started</span>
        <span>Person</span>
        <span className='text-right' title={ACTIVE_TIME_HINT}>
          Length
        </span>
        <span className='@lg:block hidden'>Version</span>
        <span className='@2xl:block hidden'>Screens</span>
        <span className='text-right'>Problems</span>
      </div>
      {replays.map((r) => (
        <SessionRow
          key={r.recordingId}
          replay={r}
          selected={r.recordingId === selected}
          onSelect={() => onSelect(r)}
          version={versionOf(r.buildId)}
        />
      ))}
    </div>
  </div>
);

const SessionRow = ({
  replay,
  selected,
  onSelect,
  version
}: {
  replay: ReplaySummary;
  selected: boolean;
  onSelect: () => void;
  version: string | null;
}) => {
  const started = new Date(replay.startedAt).toLocaleString();
  const person = personLabel(replay);
  return (
    <div
      className={cn(
        "relative col-span-full grid grid-cols-subgrid items-baseline border-border/60 border-b px-3 py-2 text-xs transition-colors last:border-b-0",
        selected ? "bg-muted" : "hover:bg-muted/40"
      )}
      data-testid={`admin-app-sessions-row-${replay.recordingId}`}
    >
      {/* The row's one control, stretched over it; the absolute time is on hover. */}
      <button
        type='button'
        aria-pressed={selected}
        aria-label={`Play the session of ${person} started ${started}`}
        title={started}
        onClick={onSelect}
        className='whitespace-nowrap text-left tabular-nums after:absolute after:inset-0 focus-visible:outline-none focus-visible:after:ring-1 focus-visible:after:ring-ring'
      >
        {relativeTime(replay.startedAt)}
      </button>
      <span className='min-w-0'>
        <span
          className={cn(
            "block truncate font-mono",
            !replay.userEmail && !replay.userName && "text-muted-foreground"
          )}
        >
          {person}
        </span>
        {/* What the app tagged the session with (`tagSession`). */}
        {replay.tags?.length ? (
          <span
            className='block truncate font-mono text-muted-foreground'
            title={replay.tags.join("\n")}
            data-testid={`admin-app-sessions-row-${replay.recordingId}-tags`}
          >
            {replay.tags.join(" · ")}
          </span>
        ) : null}
        {/* Why the session is worth watching, when it is: the server's own words. */}
        {replay.reason ? (
          <span
            className='block truncate text-muted-foreground'
            data-testid={`admin-app-sessions-row-${replay.recordingId}-reason`}
          >
            {replay.reason}
          </span>
        ) : null}
      </span>
      <span className='text-right tabular-nums'>{formatClock(activeTime(replay))}</span>
      <span
        className='@lg:block hidden min-w-0 truncate font-mono'
        title={version ? `${version} · build ${replay.buildId}` : undefined}
        data-testid={`admin-app-sessions-row-${replay.recordingId}-version`}
      >
        {version ?? <span className='text-muted-foreground'>—</span>}
      </span>
      <Screens paths={replay.paths} />
      <ProblemBadges
        rageClicks={replay.rageClicks}
        errors={replay.errors}
        networkErrors={replay.networkErrors}
        deadClicks={replay.deadClicks ?? 0}
        testId={`admin-app-sessions-row-${replay.recordingId}-problems`}
      />
    </div>
  );
};
