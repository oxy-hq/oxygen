import { PauseIcon, PlayIcon } from "@phosphor-icons/react";
import { useRef, useState } from "react";
import { Button } from "@/components/ui/shadcn/button";
import { Slider } from "@/components/ui/shadcn/slider";
import { cn } from "@/libs/shadcn/utils";
import { ADMIN_TONE } from "@/pages/admin/components/adminTone";
import { ConsoleToggle } from "../ConsoleToggle";
import { MOMENT_LOOK } from "./ProblemBadges";
import { SegmentToggle } from "./SegmentToggle";
import { formatClock, type Marker } from "./timeline";
import type { ReplayerControls } from "./useReplayer";

const SPEEDS = [1, 2, 4, 8].map((value) => ({ value, label: `${value}×` }));

/**
 * The player's own controls, drawn with the console's: play and pause, the clock, a
 * scrubber with the session's moments marked above it, speed, and skipping the
 * stretches where nobody did anything.
 */
export const ReplayControls = ({
  player,
  markers,
  speed,
  onSpeed,
  skipInactive,
  onSkipInactive
}: {
  player: ReplayerControls;
  markers: Marker[];
  speed: number;
  onSpeed: (speed: number) => void;
  skipInactive: boolean;
  onSkipInactive: (skip: boolean) => void;
}) => {
  // While the thumb is dragged it leads; the player seeks once, where it is let go.
  const [dragging, setDragging] = useState<number | null>(null);
  const at = dragging ?? player.current;

  return (
    <div className='flex flex-col gap-2' data-testid='admin-app-session-controls'>
      <Scrubber
        at={at}
        total={player.total}
        markers={markers}
        onDrag={setDragging}
        onRelease={() => setDragging(null)}
        onCommit={(to) => {
          setDragging(null);
          player.seek(to);
        }}
      />
      <div className='flex flex-wrap items-center gap-2 text-xs'>
        <Button
          variant='outline'
          size='sm'
          className='size-7 p-0'
          onClick={player.toggle}
          aria-label={player.playing ? "Pause" : "Play"}
          data-testid='admin-app-session-play'
        >
          {player.playing ? <PauseIcon className='size-3.5' /> : <PlayIcon className='size-3.5' />}
        </Button>
        <span className='tabular-nums' data-testid='admin-app-session-clock'>
          {formatClock(at)}{" "}
          <span className='text-muted-foreground'>/ {formatClock(player.total)}</span>
        </span>
        {player.skipping ? (
          <span className='text-muted-foreground'>Skipping inactivity…</span>
        ) : null}
        <span className='ml-auto flex items-center gap-2'>
          <SegmentToggle
            value={speed}
            options={SPEEDS}
            onChange={onSpeed}
            label='Playback speed'
            testId='admin-app-session-speed'
          />
          <ConsoleToggle
            pressed={skipInactive}
            onChange={onSkipInactive}
            title='Fast-forward through stretches with no input'
            testId='admin-app-session-skip-inactive'
          >
            Skip inactivity
          </ConsoleToggle>
        </span>
      </div>
    </div>
  );
};

/**
 * The position slider, with each moment's tick above the track in its kind's colour.
 *
 * Only a pointer drags: while one holds the thumb, its position leads the clock until it
 * is let go, and letting go hands the clock back to the player (`onRelease`) whether or
 * not the drag seeks: Radix commits only a value that differs from the one the press
 * began at, so a drag let go where it began commits nothing. A key moves the position by
 * its commit alone. Radix calls `onValueCommit` for a key before `onValueChange` (inside
 * its state update), so a change taken then would hold the thumb, and the clock, at the
 * key's value while the player moved on.
 */
const Scrubber = ({
  at,
  total,
  markers,
  onDrag,
  onRelease,
  onCommit
}: {
  at: number;
  total: number;
  markers: Marker[];
  onDrag: (at: number) => void;
  onRelease: () => void;
  onCommit: (at: number) => void;
}) => {
  const held = useRef(false);
  // Runs before Radix's own pointer-up, which then commits the value if it moved.
  const release = () => {
    held.current = false;
    onRelease();
  };
  return (
    <div className='relative pt-2.5' data-testid='admin-app-session-scrubber'>
      <div className='pointer-events-none absolute inset-x-0 top-0 h-2' aria-hidden>
        {markers.map((m) => (
          <span
            key={m.key}
            className={cn(
              "-translate-x-1/2 absolute top-0 h-2 w-0.5",
              ADMIN_TONE[MOMENT_LOOK[m.kind].tone].dot
            )}
            style={{ left: `${m.left}%` }}
            data-testid={`admin-app-session-marker-${m.kind}`}
          />
        ))}
      </div>
      <Slider
        value={[Math.min(at, Math.max(total, 1))]}
        min={0}
        max={Math.max(total, 1)}
        step={100}
        disabled={total <= 0}
        onPointerDown={() => {
          held.current = true;
        }}
        onPointerUp={release}
        onPointerCancel={release}
        onValueChange={([value]) => {
          if (held.current) onDrag(value);
        }}
        onValueCommit={([value]) => {
          held.current = false;
          onCommit(value);
        }}
        aria-label='Position in the recording'
      />
    </div>
  );
};
