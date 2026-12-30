// @vitest-environment jsdom
import { cleanup, render, waitFor } from "@testing-library/react";
import { useState } from "react";
import type { eventWithTime } from "rrweb";
import { afterEach, beforeAll, describe, expect, it } from "vitest";
import {
  allowSandboxedIframes,
  click,
  fullSnapshot,
  meta,
  screenChange,
  shownScreen
} from "../__tests__/realRrweb";
import { useSnapshotReplay } from "./useSnapshotReplay";

/**
 * The page a heatmap is drawn over, from rrweb's real `Replayer`: the frame of the sample
 * recording at the sample click's time (its `oxy-click` event's own timestamp), paused.
 * Unlike the player's seek, the click's own moment is left out on purpose: the click
 * landed on the page as it was before it, and a screen change it caused can carry the
 * same millisecond. At or before the first full snapshot, rrweb's own first frame (drawn
 * on a timer when the player is made) is the page.
 */

beforeAll(allowSandboxedIframes);
afterEach(cleanup);

const T = 1_700_000_000_000;
const SNAPSHOT_AT = 3;
const CLICK_AT = 2_000;

const LAST_CLICK_AT = 5_000;

/** Home, a click on it that opens Long in the same millisecond, Short, and a last click. */
const events = (): eventWithTime[] => [
  meta(T),
  fullSnapshot(T + SNAPSHOT_AT),
  click(T + CLICK_AT),
  screenChange(T + CLICK_AT, "Long"),
  screenChange(T + 4_000, "Short"),
  click(T + LAST_CLICK_AT)
];

const Snapshot = ({ atMs }: { atMs: number }) => {
  // One recording per mount: the hook redraws whenever it is handed new events.
  const [recording] = useState(events);
  const { stageRef } = useSnapshotReplay(recording, atMs);
  return <div ref={stageRef} />;
};

const drawnAt = async (atMs: number) => {
  const { container, unmount } = render(<Snapshot atMs={atMs} />);
  // rrweb draws the first page on a timer; anything later is drawn by `pause` at once.
  await waitFor(() => expect(shownScreen(container)).not.toBeNull());
  await new Promise((resolve) => setTimeout(resolve, 20));
  const screen = shownScreen(container);
  unmount();
  return screen;
};

describe("useSnapshotReplay with rrweb's real replayer", () => {
  it("a sample at the first event, or inside the first full snapshot, draws the first page", async () => {
    for (const at of [0, 1, SNAPSHOT_AT]) {
      expect({ at, screen: await drawnAt(T + at) }).toEqual({ at, screen: "Home" });
    }
  });

  it("a click draws the page it landed on, not the screen it opened", async () => {
    expect(await drawnAt(T + CLICK_AT)).toBe("Home");
    expect(await drawnAt(T + CLICK_AT + 1)).toBe("Long");
  });

  it("a sample that is the recording's last event draws the screen it landed on", async () => {
    expect(await drawnAt(T + LAST_CLICK_AT)).toBe("Short");
  });
});
