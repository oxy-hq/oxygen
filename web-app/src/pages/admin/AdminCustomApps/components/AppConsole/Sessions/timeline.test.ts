import { describe, expect, it } from "vitest";
import {
  type Click,
  clicksOf,
  currentMomentIndex,
  formatClock,
  inferBasePath,
  type Moment,
  markerPositions,
  notableMoments,
  type ReplayEvent,
  rageBursts,
  recordingSpan,
  screenKeysOf,
  screenOf,
  viewportOf
} from "./timeline";

const BASE = "/customer-apps/acme/ops";

const meta = (timestamp: number, href: string, width = 1024, height = 768): ReplayEvent => ({
  type: 4,
  timestamp,
  data: { href, width, height }
});
const custom = (timestamp: number, tag: string, payload: Record<string, unknown>): ReplayEvent => ({
  type: 5,
  timestamp,
  data: { tag, payload }
});
const click = (timestamp: number, x: number, y: number): ReplayEvent => ({
  type: 3,
  timestamp,
  data: { source: 2, type: 2, id: 1, x, y }
});
const clicks = (...at: [number, number, number][]): Click[] =>
  at.map(([t, x, y]) => ({ at: t, x, y }));

describe("formatClock", () => {
  it("reads minutes and seconds, then hours", () => {
    expect(formatClock(0)).toBe("0:00");
    expect(formatClock(65_432)).toBe("1:05");
    expect(formatClock(3_725_000)).toBe("1:02:05");
  });

  it("is 0:00 for anything that is not a time", () => {
    expect(formatClock(-5)).toBe("0:00");
    expect(formatClock(Number.NaN)).toBe("0:00");
  });
});

describe("rageBursts", () => {
  // The backend's own cases (`replay/summary.rs`), so the list's badge and the player agree.
  it("counts three fast clicks in one place once, however long the burst runs", () => {
    expect(rageBursts(clicks([0, 5, 5], [300, 8, 6], [600, 6, 9], [900, 5, 5]))).toEqual([
      { at: 0, clicks: 4 }
    ]);
  });

  it("does not count clicks too far apart in time or space", () => {
    expect(rageBursts(clicks([0, 5, 5], [1500, 5, 5], [3000, 5, 5]))).toEqual([]);
    expect(rageBursts(clicks([0, 0, 0], [100, 200, 0], [200, 400, 0]))).toEqual([]);
  });

  it("counts two separate bursts twice, each from its first click", () => {
    const two = clicks(
      [0, 0, 0],
      [100, 0, 0],
      [200, 0, 0],
      [5000, 0, 0],
      [5100, 0, 0],
      [5200, 0, 0]
    );
    expect(rageBursts(two)).toEqual([
      { at: 0, clicks: 3 },
      { at: 5000, clicks: 3 }
    ]);
  });

  it("needs three: two quick clicks are a double click, not rage", () => {
    expect(rageBursts(clicks([0, 0, 0], [100, 0, 0]))).toEqual([]);
  });

  it("chains each click to the one before, so a burst can outlast one window", () => {
    expect(rageBursts(clicks([0, 0, 0], [900, 0, 0], [1800, 0, 0]))).toEqual([
      { at: 0, clicks: 3 }
    ]);
  });

  it("holds the edges of the window and radius inside the burst", () => {
    expect(rageBursts(clicks([0, 0, 0], [1000, 32, 0], [2000, 32, 32]))).toHaveLength(1);
    expect(rageBursts(clicks([0, 0, 0], [1001, 0, 0], [2002, 0, 0]))).toHaveLength(0);
    expect(rageBursts(clicks([0, 0, 0], [10, 33, 0], [20, 66, 0]))).toHaveLength(0);
  });
});

describe("clicksOf", () => {
  it("reads rrweb's clicks only, as offsets from the start", () => {
    const events: ReplayEvent[] = [
      meta(1000, "https://h/x"),
      click(1200, 10, 20),
      { type: 3, timestamp: 1300, data: { source: 2, type: 1, x: 1, y: 1 } }, // mousedown
      { type: 3, timestamp: 1400, data: { source: 1, positions: [] } }, // mousemove
      custom(1500, "oxy-click", { x: 10, y: 20 })
    ];
    expect(clicksOf(events, 1000)).toEqual([{ at: 200, x: 10, y: 20 }]);
  });
});

describe("recordingSpan and viewportOf", () => {
  it("spans the earliest to the latest event, in any order", () => {
    expect(recordingSpan([click(5000, 0, 0), meta(1000, "/"), click(3000, 0, 0)])).toEqual({
      start: 1000,
      end: 5000,
      total: 4000
    });
    expect(recordingSpan([])).toEqual({ start: 0, end: 0, total: 0 });
  });

  it("takes the viewport from the first page load", () => {
    expect(viewportOf([click(1, 0, 0), meta(2, "/", 390, 844), meta(3, "/", 1280, 800)])).toEqual({
      width: 390,
      height: 844
    });
    expect(viewportOf([click(1, 0, 0)])).toBeNull();
  });
});

describe("inferBasePath and screenOf", () => {
  it("finds the base the first screen was read under", () => {
    expect(inferBasePath(`https://h${BASE}/checklists?id=7`, "/checklists")).toBe(BASE);
    expect(inferBasePath(`https://h${BASE}/`, "/")).toBe(BASE);
    expect(inferBasePath("https://shop.example.com/checklists", "/checklists")).toBe("");
    expect(inferBasePath(null, "/checklists")).toBe("");
  });

  it("strips the base, the origin, the query and the hash", () => {
    expect(screenOf(`https://x.y${BASE}/a/b?q=1#h`, BASE)).toBe("/a/b");
    expect(screenOf(`${BASE}/`, BASE)).toBe("/");
    expect(screenOf("https://x.y", BASE)).toBe("/");
    expect(screenOf("/temperature", BASE)).toBe("/temperature");
  });

  it("keeps the screen parameters an app names, in its order, and drops the rest", () => {
    const keys = screenKeysOf(["/", "/?module=tasks", "/list?module=reports&view=week"]);
    expect(keys).toEqual(["module", "view"]);
    expect(screenOf(`https://x.y${BASE}/?id=9&module=tasks#top`, BASE, keys)).toBe(
      "/?module=tasks"
    );
    expect(screenOf(`${BASE}/list?view=week+plan&module=r%C3%A9ports`, BASE, keys)).toBe(
      "/list?module=r%C3%A9ports&view=week+plan"
    );
    expect(screenOf(`${BASE}/?id=9`, BASE, keys)).toBe("/");
  });

  it("finds the base under a first screen that carries a parameter", () => {
    expect(inferBasePath(`https://h${BASE}/?module=tasks&id=7`, "/?module=tasks")).toBe(BASE);
  });

  it("strips a base only at a path boundary", () => {
    expect(screenOf("/a/shopping", "/a/shop")).toBe("/a/shopping");
    expect(screenOf("/a/shop/cart", "/a/shop")).toBe("/cart");
  });
});

describe("notableMoments", () => {
  const events: ReplayEvent[] = [
    meta(1000, `https://h${BASE}/checklists?id=7`),
    { type: 2, timestamp: 1001, data: {} },
    custom(1500, "oxy-network", { method: "GET", path: "/api/list", status: 200, ms: 40 }),
    custom(2000, "oxy-nav", { path: "/temperature" }),
    custom(2100, "oxy-nav", { path: "/temperature" }),
    meta(2200, `https://h${BASE}/temperature`),
    custom(2500, "oxy-network", { method: "POST", path: "/api/save", status: 500, ms: 312.4 }),
    custom(2600, "oxy-network", { method: "GET", path: "/api/ping", status: 0 }),
    custom(3000, "oxy-error", {
      name: "TypeError",
      message: "x is undefined",
      path: "/temperature"
    }),
    custom(3100, "oxy-click", { path: "/temperature", x: 1, y: 1 }),
    click(4000, 100, 100),
    click(4300, 102, 101),
    click(4600, 101, 99)
  ];
  const moments = notableMoments(events, BASE);

  it("lists screens once each, failures, errors and rage clicks, in time order", () => {
    expect(moments.map((m) => [m.kind, m.at, m.title, m.detail])).toEqual([
      ["screen", 0, "/checklists", undefined],
      ["screen", 1000, "/temperature", undefined],
      ["network", 1500, "POST /api/save", "500 · 312 ms"],
      ["network", 1600, "GET /api/ping", "no response"],
      ["error", 2000, "TypeError", "x is undefined"],
      ["rage", 3000, "Rage click", "3 clicks on /temperature"]
    ]);
  });

  it("gives every moment its own key", () => {
    expect(new Set(moments.map((m) => m.key)).size).toBe(moments.length);
  });

  it("reads a page load with the app's screen parameters, so a module is a screen", () => {
    const routed: ReplayEvent[] = [
      meta(0, `https://h${BASE}/?module=tasks&id=4`),
      custom(10, "oxy-nav", { path: "/?module=tasks" }),
      custom(900, "oxy-nav", { path: "/?module=reports" })
    ];
    const titles = (keys: string[]) =>
      notableMoments(routed, BASE, keys)
        .filter((m) => m.kind === "screen")
        .map((m) => m.title);
    expect(titles(["module"])).toEqual(["/?module=tasks", "/?module=reports"]);
  });

  it("ignores malformed events rather than failing on them", () => {
    const junk: ReplayEvent[] = [
      meta(0, "/"),
      { type: 5, timestamp: 1, data: null },
      { type: 5, timestamp: 2, data: { tag: 7 } },
      { type: 5, timestamp: 3, data: { tag: "oxy-network", payload: "nope" } },
      { type: 4, timestamp: 4, data: { href: 42 } }
    ];
    expect(notableMoments(junk, "").map((m) => m.kind)).toEqual(["screen", "network"]);
  });
});

describe("markerPositions", () => {
  const moment = (kind: Moment["kind"], at: number): Moment => ({
    key: `${kind}-${at}`,
    kind,
    at,
    title: kind
  });

  it("places each moment by its share of the recording, leaving out the first screen", () => {
    const markers = markerPositions(
      [moment("screen", 0), moment("error", 250), moment("screen", 500), moment("rage", 1000)],
      1000
    );
    expect(markers.map((m) => [m.kind, m.left])).toEqual([
      ["error", 25],
      ["screen", 50],
      ["rage", 100]
    ]);
  });

  it("keeps markers on the track, and at the start of an empty recording", () => {
    expect(markerPositions([moment("error", 2000)], 1000)[0].left).toBe(100);
    expect(markerPositions([moment("error", 0)], 0)[0].left).toBe(0);
  });
});

describe("currentMomentIndex", () => {
  const moments = [0, 1000, 5000].map((at) => ({
    key: `${at}`,
    kind: "screen" as const,
    at,
    title: ""
  }));

  it("is the latest moment the playhead has reached", () => {
    expect(currentMomentIndex(moments, 0)).toBe(0);
    expect(currentMomentIndex(moments, 4999)).toBe(1);
    expect(currentMomentIndex(moments, 9000)).toBe(2);
    expect(currentMomentIndex([], 10)).toBe(-1);
  });
});
