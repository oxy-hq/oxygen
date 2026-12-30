import { describe, expect, it } from "vitest";
import {
  activeThenIdle,
  afterRead,
  hasLeft,
  idleLabel,
  isIdle,
  LEFT_AFTER_MS,
  liveBaseline,
  livePeople,
  peopleCount,
  screensNow
} from "./live";

describe("screensNow", () => {
  it("counts people per screen, busiest first, then by path", () => {
    expect(
      screensNow([
        { currentPath: "/b" },
        { currentPath: "/a" },
        { currentPath: "/checklists" },
        { currentPath: "/checklists" },
        { currentPath: "" }
      ])
    ).toEqual([
      { path: "/checklists", people: 2 },
      { path: "/", people: 1 },
      { path: "/a", people: 1 },
      { path: "/b", people: 1 }
    ]);
    expect(screensNow([])).toEqual([]);
  });
});

describe("hasLeft", () => {
  it("calls a person gone once nothing new came for the whole wait", () => {
    expect(hasLeft(0, LEFT_AFTER_MS - 1)).toBe(false);
    expect(hasLeft(0, LEFT_AFTER_MS)).toBe(true);
  });
});

describe("afterRead", () => {
  const watching = { lastNewAt: 0, leftAt: null };

  it("stays live through a short quiet, and calls the person gone after the whole wait", () => {
    expect(afterRead(watching, 0, LEFT_AFTER_MS - 1)).toBe(watching);
    expect(afterRead(watching, 0, LEFT_AFTER_MS)).toEqual({ lastNewAt: 0, leftAt: 0 });
  });

  it("keeps the time they went quiet while they stay gone", () => {
    const gone = { lastNewAt: 0, leftAt: 0 };
    expect(afterRead(gone, 0, LEFT_AFTER_MS * 5)).toBe(gone);
  });

  it("is live again, from now, as soon as something new arrives", () => {
    const gone = { lastNewAt: 0, leftAt: 0 };
    expect(afterRead(gone, 3, 420_000)).toEqual({ lastNewAt: 420_000, leftAt: null });
  });
});

describe("liveBaseline", () => {
  it("starts from the newest event read, in any order", () => {
    expect(liveBaseline([{ timestamp: 5 }, { timestamp: 9 }, { timestamp: 7 }])).toBe(9);
    expect(liveBaseline([])).toBeNull();
  });
});

describe("peopleCount", () => {
  it("says person or people", () => {
    expect(peopleCount(1)).toBe("1 person");
    expect(peopleCount(0)).toBe("0 people");
    expect(peopleCount(3)).toBe("3 people");
  });
});

describe("idle people", () => {
  it("calls a person idle only when the server gave how long", () => {
    expect(isIdle({ idleSeconds: 240 })).toBe(true);
    expect(isIdle({ idleSeconds: 0 })).toBe(true);
    expect(isIdle({ idleSeconds: null })).toBe(false);
    // A server older than the field lists active people only.
    expect(isIdle({})).toBe(false);
  });

  it("says how long in whole minutes, never less than one", () => {
    expect(idleLabel(60)).toBe("Idle 1 min");
    expect(idleLabel(119)).toBe("Idle 1 min");
    expect(idleLabel(240)).toBe("Idle 4 min");
    expect(idleLabel(899)).toBe("Idle 14 min");
    expect(idleLabel(30)).toBe("Idle 1 min");
  });

  it("puts every active person before every idle one, each in the order given", () => {
    const viewers = [
      { recordingId: "idle-a", idleSeconds: 90 },
      { recordingId: "active-a", idleSeconds: null },
      { recordingId: "idle-b", idleSeconds: 300 },
      { recordingId: "active-b" }
    ];
    const { active, idle } = activeThenIdle(viewers);
    expect(active.map((v) => v.recordingId)).toEqual(["active-a", "active-b"]);
    expect(idle.map((v) => v.recordingId)).toEqual(["idle-a", "idle-b"]);
  });
});

describe("livePeople", () => {
  const row = (userId: string, idleSeconds: number | null, recordingId = `${userId}-r`) => ({
    userId,
    recordingId,
    idleSeconds
  });
  it("counts a person with two tabs once, as active when either tab is", () => {
    expect(livePeople([row("a", null, "a1"), row("a", 120, "a2"), row("b", 300)])).toEqual({
      active: 1,
      idle: 1
    });
  });
  it("counts two idle tabs of one person as one idle person", () => {
    expect(livePeople([row("a", 90, "a1"), row("a", 400, "a2")])).toEqual({ active: 0, idle: 1 });
  });
  it("falls back to the recording when the row names no user", () => {
    expect(livePeople([row("", null, "r1"), row("", null, "r2")])).toEqual({ active: 2, idle: 0 });
  });
});
