import "rrweb/dist/style.css";
import "./replayCursor.css";
import { useLayoutEffect, useRef } from "react";
import { useElementWidth } from "../AppMap/useElementWidth";
import type { ReplayerControls } from "./useReplayer";

/**
 * What the window keeps for everything around the stage in the session dialog: its
 * header, the panel's, the scrubber and the buttons. The stage takes the rest, so the
 * controls stay in view.
 */
const AROUND_STAGE_PX = 300;
const MIN_HEIGHT_PX = 320;

/**
 * Where the recording plays: the recorded page at its own viewport size, scaled down
 * (never up) to the panel's width and a share of the window's height, so the aspect
 * ratio the person saw is the one shown. rrweb lays the page out at full size inside
 * its wrapper; the wrapper is scaled from its top-left corner and the stage is sized
 * to the scaled result, which clips the full-size layout box around it.
 */
export const ReplayStage = ({
  player
}: {
  /** A recorded player or a live one: anything that mounts rrweb into `stageRef`. */
  player: Pick<ReplayerControls, "stageRef" | "viewport" | "wrapper">;
}) => {
  const box = useRef<HTMLDivElement>(null);
  const width = useElementWidth(box);
  const { viewport, wrapper } = player;
  const maxHeight = Math.max(MIN_HEIGHT_PX, window.innerHeight - AROUND_STAGE_PX);
  const scale = width > 0 ? Math.min(1, width / viewport.width, maxHeight / viewport.height) : 0;

  useLayoutEffect(() => {
    if (!wrapper) return;
    wrapper.style.transformOrigin = "0 0";
    wrapper.style.transform = `scale(${scale})`;
    // The pointer is drawn inside the scaled page; this holds it at one size on screen.
    if (scale > 0) wrapper.style.setProperty("--oxy-replay-unscale", String(1 / scale));
  }, [wrapper, scale]);

  return (
    <div
      ref={box}
      className='flex justify-center bg-muted/40'
      data-testid='admin-app-session-stage'
    >
      {/* rrweb mounts its wrapper in here; React renders nothing inside it. */}
      <div
        ref={player.stageRef}
        className='oxy-replay relative overflow-hidden bg-background'
        style={{
          width: Math.round(viewport.width * scale),
          height: Math.round(viewport.height * scale)
        }}
      />
    </div>
  );
};
