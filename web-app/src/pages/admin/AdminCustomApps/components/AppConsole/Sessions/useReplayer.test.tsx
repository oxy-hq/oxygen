// @vitest-environment jsdom
import { act, cleanup, render, waitFor } from "@testing-library/react";
import type { eventWithTime } from "rrweb";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import {
  allowSandboxedIframes,
  click,
  fullSnapshot,
  meta,
  screenChange,
  shownScreen
} from "./__tests__/realRrweb";
import { type ReplayerControls, useReplayer } from "./useReplayer";

/**
 * The real rrweb `Replayer`, not the stand-in the page tests use: what is checked here is
 * the frame rrweb draws where the scrubber is let go while paused. rrweb's `pause(offset)`
 * draws at once only the events strictly older than `offset`, so a seek handed straight
 * to it left the stage on the screen it was on (Home after the end), or a step behind the
 * clock (a screen change at its own moment, the last change at the end).
 */

beforeAll(allowSandboxedIframes);
afterEach(cleanup);

const T = 1_700_000_000_000;
/** The recorder stamps the page a few milliseconds after the Meta event that opens it. */
const SNAPSHOT_AT = 3;
const LONG_AT = 2_000;
const SHORT_AT = 4_000;

/** Home, then Long, then Short; with `tail`, a click after the last change. */
const twoScreens = ({ tail }: { tail: boolean }): eventWithTime[] => [
  meta(T),
  fullSnapshot(T + SNAPSHOT_AT),
  screenChange(T + LONG_AT, "Long"),
  screenChange(T + SHORT_AT, "Short"),
  ...(tail ? [click(T + SHORT_AT + 300)] : [])
];

let player: ReplayerControls;
const Player = ({ events }: { events: eventWithTime[] }) => {
  player = useReplayer(events, { speed: 1, skipInactive: false });
  return <div ref={player.stageRef} />;
};

/** The player, mounted and showing its first screen. */
async function mounted(events: eventWithTime[]) {
  const { container } = render(<Player events={events} />);
  await waitFor(() => expect(shownScreen(container)).toBe("Home"));
  return container;
}

const seek = (at: number) => act(() => player.seek(at));

describe("useReplayer seeking while paused, with rrweb's real replayer", () => {
  it("Home after the end shows the first screen again, at 0:00", async () => {
    const stage = await mounted(twoScreens({ tail: true }));
    seek(player.total);
    expect(shownScreen(stage)).toBe("Short");

    seek(0);
    expect(shownScreen(stage)).toBe("Home");
    expect(player.current).toBe(0);
    expect(player.playing).toBe(false);
  });

  it("a time inside the first full snapshot, or at its own time, shows the first screen", async () => {
    const stage = await mounted(twoScreens({ tail: true }));
    for (const at of [1, SNAPSHOT_AT]) {
      seek(player.total);
      expect(shownScreen(stage)).toBe("Short");
      seek(at);
      expect({ at, screen: shownScreen(stage) }).toEqual({ at, screen: "Home" });
      expect(player.current).toBe(at);
    }
  });

  it("the end shows the last change, when that change is the recording's last event", async () => {
    const stage = await mounted(twoScreens({ tail: false }));
    seek(player.total);
    expect(player.current).toBe(SHORT_AT);
    expect(shownScreen(stage)).toBe("Short");
  });

  it("a screen change's own moment shows that screen, forward and back", async () => {
    const stage = await mounted(twoScreens({ tail: true }));
    seek(LONG_AT);
    expect(shownScreen(stage)).toBe("Long");
    seek(LONG_AT - 1);
    expect(shownScreen(stage)).toBe("Home");
    seek(SHORT_AT);
    expect(shownScreen(stage)).toBe("Short");
    seek(LONG_AT);
    expect(shownScreen(stage)).toBe("Long");
    expect(player.current).toBe(LONG_AT);
  });

  it("play after Home starts from the first screen and goes on to the next", async () => {
    const events = twoScreens({ tail: true });
    const stage = await mounted(events);
    seek(player.total);
    seek(0);
    act(() => player.toggle());
    expect(player.playing).toBe(true);
    expect(shownScreen(stage)).toBe("Home");
    // From 0:00, then on: Long is 2 s in. Seek ahead while playing to reach it sooner.
    seek(LONG_AT - 50);
    await waitFor(() => expect(shownScreen(stage)).toBe("Long"));
    act(() => player.toggle());
  });
});
