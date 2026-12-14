import { cn } from "@/libs/shadcn/utils";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import { MOMENT_LOOK } from "./ProblemBadges";
import { currentMomentIndex, formatClock, type Moment } from "./timeline";

/**
 * The session's notable moments in order: screens reached, uncaught errors, failed
 * requests and rage clicks. A row jumps the player there; the moment the playhead has
 * most recently passed is marked, so the list follows the replay.
 */
export const SessionMoments = ({
  moments,
  current,
  onSeek
}: {
  moments: Moment[];
  current: number;
  onSeek: (at: number) => void;
}) => {
  if (moments.length === 0) {
    return (
      <p className='text-muted-foreground text-xs' data-testid='admin-app-session-moments-empty'>
        Nothing to jump to: no screen change, error, failed request or rage click.
      </p>
    );
  }
  const active = currentMomentIndex(moments, current);
  return (
    <ol className='-m-3 max-h-96 overflow-y-auto' data-testid='admin-app-session-moments'>
      {moments.map((m, i) => (
        <MomentRow key={m.key} moment={m} active={i === active} onSeek={onSeek} />
      ))}
    </ol>
  );
};

const MomentRow = ({
  moment,
  active,
  onSeek
}: {
  moment: Moment;
  active: boolean;
  onSeek: (at: number) => void;
}) => {
  const { icon: Icon, tone } = MOMENT_LOOK[moment.kind];
  return (
    <li className='border-border/60 border-b last:border-b-0'>
      <button
        type='button'
        onClick={() => onSeek(moment.at)}
        aria-current={active ? "step" : undefined}
        data-testid={`admin-app-session-moment-${moment.kind}`}
        className={cn(
          "flex w-full items-start gap-2 px-3 py-1.5 text-left text-xs transition-colors focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-ring focus-visible:ring-inset",
          active ? "bg-muted" : "hover:bg-muted/40"
        )}
      >
        <span className='min-w-9 shrink-0 font-mono text-muted-foreground tabular-nums'>
          {formatClock(moment.at)}
        </span>
        <Icon className={cn("mt-0.5 size-3 shrink-0", ADMIN_TONE[tone].text)} aria-hidden />
        <span className='min-w-0'>
          <span
            className={cn(
              "block break-words",
              (moment.kind === "screen" || moment.kind === "network") && "font-mono"
            )}
          >
            {moment.title}
          </span>
          {moment.detail ? (
            <span className='block whitespace-pre-wrap break-words text-muted-foreground'>
              {moment.detail}
            </span>
          ) : null}
        </span>
      </button>
    </li>
  );
};
