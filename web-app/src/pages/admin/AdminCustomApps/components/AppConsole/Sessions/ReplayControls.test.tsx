// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { ReplayControls } from "./ReplayControls";
import type { ReplayerControls } from "./useReplayer";

afterEach(cleanup);

/**
 * jsdom has no pointer capture and lays nothing out: a drag needs both. The track is
 * 700 px wide from 0, so with a 7 s recording each pixel is 10 ms.
 */
beforeAll(() => {
  const captured = new Set<number>();
  Object.assign(HTMLElement.prototype, {
    setPointerCapture: (id: number) => captured.add(id),
    releasePointerCapture: (id: number) => captured.delete(id),
    hasPointerCapture: (id: number) => captured.has(id)
  });
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue({
    left: 0,
    top: 0,
    right: 700,
    bottom: 10,
    width: 700,
    height: 10,
    x: 0,
    y: 0,
    toJSON: () => ({})
  } as DOMRect);
});

const player = (over: Partial<ReplayerControls>): ReplayerControls => ({
  stageRef: { current: null },
  wrapper: null,
  viewport: { width: 1024, height: 700 },
  playing: false,
  skipping: false,
  current: 0,
  total: 7_000,
  toggle: vi.fn(),
  seek: vi.fn(),
  ...over
});

const Controls = ({ p }: { p: ReplayerControls }) => (
  <ReplayControls
    player={p}
    markers={[]}
    speed={1}
    onSpeed={() => {}}
    skipInactive
    onSkipInactive={() => {}}
  />
);

const clock = () => screen.getByTestId("admin-app-session-clock").textContent;
const thumb = () => within(screen.getByTestId("admin-app-session-scrubber")).getByRole("slider");

describe("ReplayControls scrubber", () => {
  it("a key seeks once, and the clock then follows the player, not the key", () => {
    const seek = vi.fn();
    const { rerender } = render(<Controls p={player({ current: 7_000, seek })} />);
    expect(clock()).toBe("0:07 / 0:07");

    // Home: Radix commits a key's value before it reports the change.
    fireEvent.keyDown(thumb(), { key: "Home" });
    expect(seek).toHaveBeenCalledTimes(1);
    expect(seek).toHaveBeenCalledWith(0);
    rerender(<Controls p={player({ current: 0, seek })} />);
    expect(clock()).toBe("0:00 / 0:07");

    // Played on from there: the clock and the thumb move with the player.
    rerender(<Controls p={player({ current: 5_000, playing: true, seek })} />);
    expect(clock()).toBe("0:05 / 0:07");
    expect(thumb().getAttribute("aria-valuenow")).toBe("5000");

    fireEvent.keyDown(thumb(), { key: "End" });
    expect(seek).toHaveBeenLastCalledWith(7_000);
    rerender(<Controls p={player({ current: 6_000, playing: true, seek })} />);
    expect(clock()).toBe("0:06 / 0:07");
  });

  it("an arrow key steps the position and seeks there", () => {
    const seek = vi.fn();
    render(<Controls p={player({ current: 2_000, seek })} />);
    fireEvent.keyDown(thumb(), { key: "ArrowRight" });
    expect(seek).toHaveBeenCalledWith(2_100);
  });

  it("a drag leads the clock while held, and seeks once where it is let go", () => {
    const seek = vi.fn();
    const { rerender } = render(<Controls p={player({ current: 1_234, playing: true, seek })} />);
    const track = screen
      .getByTestId("admin-app-session-scrubber")
      .querySelector("[data-slot=slider]");
    if (!track) throw new Error("no slider");
    fireEvent.pointerDown(track, { pointerId: 1, clientX: 300, button: 0 });
    fireEvent.pointerMove(track, { pointerId: 1, clientX: 600 });
    // The player plays on underneath; the held thumb leads.
    rerender(<Controls p={player({ current: 1_900, playing: true, seek })} />);
    expect(clock()).toBe("0:06 / 0:07");
    expect(seek).not.toHaveBeenCalled();
    fireEvent.pointerUp(track, { pointerId: 1, clientX: 600 });
    expect(seek).toHaveBeenCalledTimes(1);
    expect(seek).toHaveBeenCalledWith(6_000);
    rerender(<Controls p={player({ current: 6_300, playing: true, seek })} />);
    expect(clock()).toBe("0:06 / 0:07");
    rerender(<Controls p={player({ current: 7_000, playing: false, seek })} />);
    expect(clock()).toBe("0:07 / 0:07");
  });

  it("a drag let go where it began seeks nowhere, and the clock goes back to the player", () => {
    const seek = vi.fn();
    const { rerender } = render(<Controls p={player({ current: 2_000, seek })} />);
    const track = screen
      .getByTestId("admin-app-session-scrubber")
      .querySelector("[data-slot=slider]");
    if (!track) throw new Error("no slider");
    // Pressed at 0:05, dragged back to 0:02 where the player stands, let go there.
    fireEvent.pointerDown(track, { pointerId: 1, clientX: 500, button: 0 });
    expect(clock()).toBe("0:05 / 0:07");
    fireEvent.pointerMove(track, { pointerId: 1, clientX: 200 });
    expect(clock()).toBe("0:02 / 0:07");
    fireEvent.pointerUp(track, { pointerId: 1, clientX: 200 });
    expect(seek).not.toHaveBeenCalled();

    // Played on: the clock follows the player, not where the thumb was let go.
    rerender(<Controls p={player({ current: 4_000, playing: true, seek })} />);
    expect(clock()).toBe("0:04 / 0:07");
  });
});
