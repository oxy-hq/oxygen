/**
 * What a session recording holds, read out of its rrweb events: when it starts and
 * ends, the viewport it was recorded at, and the moments worth jumping to.
 *
 * Pure, so the player, the scrubber and the moments list read one answer, and the
 * rules (a rage click above all) can be held to the backend's by a unit test. The
 * backend counts the same things for the session list
 * (`crates/custom-apps/api-serve/src/replay/summary.rs`); a rule that differed here would
 * make a row's badge disagree with the player it opens.
 */

import { rageOf } from "./timelineClicks";

export {
  type Click,
  clicksOf,
  RAGE_MIN_CLICKS,
  RAGE_RADIUS_PX,
  RAGE_WINDOW_MS,
  type RageBurst,
  rageBursts,
  rageOf,
  recorderJudgesRage
} from "./timelineClicks";

/** rrweb's `EventType`, the members read here. */
const FULL_SNAPSHOT = 2;
const META = 4;
const CUSTOM = 5;

/** One rrweb event, as loosely as the helpers need it. The wire is not trusted. */
export type ReplayEvent = { type: number; timestamp: number; data?: unknown };

export type Viewport = { width: number; height: number };

export type MomentKind = "screen" | "error" | "network" | "rage";

/** One thing worth jumping to. `at` is milliseconds after the recording's first event. */
export type Moment = {
  key: string;
  kind: MomentKind;
  at: number;
  title: string;
  detail?: string;
};

export type Marker = { key: string; kind: MomentKind; left: number };

const record = (value: unknown): Record<string, unknown> | null =>
  typeof value === "object" && value !== null ? (value as Record<string, unknown>) : null;

const text = (value: unknown): string | null => (typeof value === "string" ? value : null);

const num = (value: unknown): number | null =>
  typeof value === "number" && Number.isFinite(value) ? value : null;

/** First and last timestamp, and the span between them. A loop: a spread of 100k
 *  timestamps into `Math.min` overflows the stack. */
export function recordingSpan(events: readonly ReplayEvent[]): {
  start: number;
  end: number;
  total: number;
} {
  let start = Number.POSITIVE_INFINITY;
  let end = Number.NEGATIVE_INFINITY;
  for (const e of events) {
    if (!Number.isFinite(e.timestamp)) continue;
    if (e.timestamp < start) start = e.timestamp;
    if (e.timestamp > end) end = e.timestamp;
  }
  if (start > end) return { start: 0, end: 0, total: 0 };
  return { start, end, total: end - start };
}

/** The viewport the page was recorded at: the first Meta event's size. */
export function viewportOf(events: readonly ReplayEvent[]): Viewport | null {
  for (const e of events) {
    if (e.type !== META) continue;
    const d = record(e.data);
    const width = num(d?.width);
    const height = num(d?.height);
    if (width && height) return { width, height };
  }
  return null;
}

/** `m:ss`, or `h:mm:ss` from an hour. Anything that is not a time is `0:00`. */
export function formatClock(ms: number): string {
  const total = Number.isFinite(ms) && ms > 0 ? Math.floor(ms / 1000) : 0;
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = String(total % 60).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${s}` : `${m}:${s}`;
}

/** A request that never got an answer (0) or answered 4xx/5xx — the backend's rule. */
export const isFailedStatus = (status: number): boolean => status === 0 || status >= 400;

/**
 * A failed request worth a moment. One the app cancelled on purpose (`cancelled`: the
 * recorder marks an abort under ten seconds after the start) did not fail; a later
 * abort, such as the SDK's own timeout, did.
 */
function networkMoment(p: Record<string, unknown>, key: string, at: number): Moment | null {
  const status = num(p.status) ?? 0;
  if (!isFailedStatus(status) || p.cancelled === true) return null;
  const ms = num(p.ms);
  const answer = status === 0 ? "no response" : String(status);
  return {
    key,
    kind: "network",
    at,
    title: `${text(p.method) ?? "GET"} ${text(p.path) ?? "?"}`,
    detail: ms === null ? answer : `${answer} · ${Math.round(ms)} ms`
  };
}

/** A URL's path with its query and hash dropped. */
function pathOf(href: string): string {
  const withoutOrigin = href.replace(/^[a-z][a-z0-9+.-]*:\/\/[^/]*/i, "");
  const path = withoutOrigin.split(/[?#]/)[0] ?? "";
  return path.startsWith("/") ? path : `/${path}`;
}

/** A URL's query, without the `?` and the hash. */
function queryOf(href: string): string {
  const withoutHash = href.split("#")[0] ?? "";
  const at = withoutHash.indexOf("?");
  return at < 0 ? "" : withoutHash.slice(at + 1);
}

/** Longest screen the recorder and the server keep, parameters included. */
const MAX_SCREEN_LEN = 256;
/** Characters kept of one screen parameter's value. */
const MAX_PARAM_VALUE = 60;

/**
 * The screen parameters an app names (`insights.screenParams`), read back from the
 * screens the server stored: a screen carries a query only for those. In the order
 * first seen, which is the build's order whenever a screen holds them all.
 */
export function screenKeysOf(screens: readonly string[]): string[] {
  const keys: string[] = [];
  for (const screen of screens) {
    for (const key of new URLSearchParams(queryOf(screen)).keys()) {
      if (!keys.includes(key)) keys.push(key);
    }
  }
  return keys;
}

/** `screen` followed by the parameters of `keys` that `href` holds: the recorder's rule. */
function withParams(screen: string, href: string, keys: readonly string[]): string {
  if (keys.length === 0) return screen;
  const query = new URLSearchParams(queryOf(href));
  const kept = new URLSearchParams();
  let out = screen;
  for (const key of keys) {
    const value = query.get(key);
    if (!value) continue;
    kept.append(key, Array.from(value).slice(0, MAX_PARAM_VALUE).join(""));
    const candidate = `${screen}?${kept.toString()}`;
    if (candidate.length > MAX_SCREEN_LEN) kept.delete(key);
    else out = candidate;
  }
  return out;
}

/**
 * The app's base path, inferred from the first page load's URL and the first screen
 * the backend read from it. A Meta event carries the full URL; the recorder's own
 * events and the session list carry the screen with the base already stripped, so
 * without this a load would read `/customer-apps/acme/ops/checklists` and a route
 * change to the same screen `/checklists`.
 */
export function inferBasePath(firstHref: string | null, firstScreen: string | null): string {
  if (!firstHref || !firstScreen) return "";
  const path = pathOf(firstHref);
  // A screen may carry the app's screen parameters; the base is in the path alone.
  const screen = pathOf(firstScreen);
  if (screen !== "/" && path.endsWith(screen)) {
    return path.slice(0, path.length - screen.length);
  }
  if (screen === "/") return path.replace(/\/+$/, "");
  return "";
}

/**
 * A URL or path as a screen: the base stripped, the hash dropped, and the query
 * dropped except the screen parameters in `keys` (`screenKeysOf`).
 */
export function screenOf(href: string, base: string, keys: readonly string[] = []): string {
  const path = pathOf(href);
  const trimmed = base.replace(/\/+$/, "");
  const under = trimmed !== "" && (path === trimmed || path.startsWith(`${trimmed}/`));
  const screen = under ? path.slice(trimmed.length) : path;
  return withParams(screen.startsWith("/") ? screen : `/${screen}`, href, keys);
}

/** The first page load's URL, for `inferBasePath`. */
export function firstHref(events: readonly ReplayEvent[]): string | null {
  for (const e of events) {
    if (e.type === META) return text(record(e.data)?.href);
  }
  return null;
}

type Custom = { tag: string; payload: Record<string, unknown> };

function customOf(e: ReplayEvent): Custom | null {
  if (e.type !== CUSTOM) return null;
  const d = record(e.data);
  const tag = text(d?.tag);
  return tag ? { tag, payload: record(d?.payload) ?? {} } : null;
}

/** The moment a custom event stands for, or `null` for one that is not notable. */
function customMoment(c: Custom, key: string, at: number): Moment | null {
  const p = c.payload;
  if (c.tag === "oxy-error") {
    const message = text(p.message);
    return { key, kind: "error", at, title: text(p.name) ?? "Error", detail: message ?? undefined };
  }
  return c.tag === "oxy-network" ? networkMoment(p, key, at) : null;
}

/**
 * The screen an event takes the person to: a page load's URL, read with the app's
 * screen parameters, or a route change's path, which the recorder already wrote as
 * a screen.
 */
function screenOfEvent(e: ReplayEvent, base: string, keys: readonly string[]): string | null {
  if (e.type === META) {
    const href = text(record(e.data)?.href);
    return href ? screenOf(href, base, keys) : null;
  }
  const c = customOf(e);
  const path = c?.tag === "oxy-nav" ? text(c.payload.path) : null;
  return path ? screenOf(path, base, screenKeysOf([path])) : null;
}

/** Each screen the person reached, once per arrival: a reload of the same screen is not one. */
function screenMoments(
  events: readonly ReplayEvent[],
  start: number,
  base: string,
  keys: readonly string[]
): Moment[] {
  const moments: Moment[] = [];
  for (const [i, e] of events.entries()) {
    const next = screenOfEvent(e, base, keys);
    if (!next || next === moments.at(-1)?.title) continue;
    moments.push({ key: `${i}`, kind: "screen", at: e.timestamp - start, title: next });
  }
  return moments;
}

/** Uncaught errors and failed requests, from the recorder's own events. */
function problemMoments(events: readonly ReplayEvent[], start: number): Moment[] {
  const moments: Moment[] = [];
  for (const [i, e] of events.entries()) {
    const c = customOf(e);
    const moment = c ? customMoment(c, `${i}`, e.timestamp - start) : null;
    if (moment) moments.push(moment);
  }
  return moments;
}

/** Each rage burst, named by the screen it happened on. */
function rageMoments(events: readonly ReplayEvent[], start: number, screens: Moment[]): Moment[] {
  const reached = screens.map((m) => ({ at: m.at, screen: m.title }));
  return rageOf(events, start).map((burst, i) => {
    const on = screenAt(reached, burst.at);
    return {
      key: `rage-${i}`,
      kind: "rage" as const,
      at: burst.at,
      title: "Rage click",
      detail: `${burst.clicks} clicks${on ? ` on ${on}` : ""}`
    };
  });
}

/**
 * The moments worth jumping to, in time order: each screen the person reached (a page
 * load or a client-side route change to a screen other than the one they were on),
 * each uncaught error, each failed request and each rage click. Clicks are not listed
 * one by one: there are hundreds, and a rage burst is the one that means something.
 */
export function notableMoments(
  events: readonly ReplayEvent[],
  base: string,
  keys: readonly string[] = []
): Moment[] {
  const { start } = recordingSpan(events);
  const screens = screenMoments(events, start, base, keys);
  // Event order first (both kinds are keyed by event index), rage bursts after, then a
  // stable sort by time: moments of the same millisecond keep the order they happened in.
  const fromEvents = [...screens, ...problemMoments(events, start)].sort(
    (a, b) => Number(a.key) - Number(b.key)
  );
  return [...fromEvents, ...rageMoments(events, start, screens)].sort((a, b) => a.at - b.at);
}

function screenAt(screens: readonly { at: number; screen: string }[], at: number): string | null {
  let found: string | null = null;
  for (const s of screens) {
    if (s.at > at) break;
    found = s.screen;
  }
  return found;
}

/**
 * Where each moment sits on a scrubber `total` ms long, as a percentage from the left.
 * The first screen is not a change of screen, so it gets no marker.
 */
export function markerPositions(moments: readonly Moment[], total: number): Marker[] {
  const firstScreen = moments.find((m) => m.kind === "screen");
  return moments
    .filter((m) => m !== firstScreen)
    .map((m) => ({
      key: m.key,
      kind: m.kind,
      left: total > 0 ? Math.min(100, Math.max(0, (m.at / total) * 100)) : 0
    }));
}

/** The index of the latest moment at or before `at`, or -1 before the first. */
export function currentMomentIndex(moments: readonly Moment[], at: number): number {
  let found = -1;
  for (let i = 0; i < moments.length; i += 1) {
    if (moments[i].at > at) break;
    found = i;
  }
  return found;
}

/** What a read of a recording says it lacks: chunks that never arrived, or a cut tail. */
export type GapInput = {
  events: readonly ReplayEvent[];
  missingChunks: number;
  truncated: boolean;
};

/**
 * The page snapshots a recording holds. Its first comes with the page load; the
 * recorder takes another after a chunk it could not deliver, and says so with an
 * `oxy-meta` marked `recovered`. When the first `oxy-meta` read is such a one, the
 * page load's own chunk never arrived.
 */
function snapshotsOf(events: readonly ReplayEvent[]): {
  full: number;
  recovered: number;
  startLost: boolean;
} {
  let full = 0;
  let recovered = 0;
  let firstRecovered: boolean | null = null;
  for (const e of events) {
    if (e.type === FULL_SNAPSHOT) full += 1;
    const c = customOf(e);
    if (c?.tag !== "oxy-meta") continue;
    const isRecovery = Boolean(c.payload.recovered);
    if (isRecovery) recovered += 1;
    firstRecovered ??= isRecovery;
  }
  return { full, recovered, startLost: firstRecovered === true };
}

const chunks = (n: number) => `${n.toLocaleString()} ${n === 1 ? "chunk" : "chunks"}`;

/**
 * What `missing` lost chunks did to the screen, given `recovered` redraws. A redraw is
 * known to follow every gap only when there are as many as missing chunks: the recorder
 * redraws at most three times, ten minutes apart, and a chunk the server could not read
 * is missing without the recorder knowing.
 */
function missingNote(missing: number, recovered: number): string {
  if (recovered === 0) return `${chunks(missing)} missing: the screen after the gap may be wrong.`;
  if (recovered < missing) {
    return `${chunks(missing)} missing; the page was redrawn after a gap, but the screen after another may be wrong.`;
  }
  return missing === 1
    ? "1 chunk missing; the page was redrawn after the gap."
    : `${chunks(missing)} missing; the page was redrawn after each gap.`;
}

/**
 * What the player says above a recording that is not whole. rrweb draws the page from
 * a snapshot and every change after it from the one before, so a lost chunk leaves the
 * screen wrong until the next snapshot: the note says whether one came. A recording
 * with no snapshot at all has no screen to draw, which is what a tab left open after
 * its person's recordings were deleted sends.
 */
export function gapNotes({ events, missingChunks, truncated }: GapInput): string[] {
  const snapshots = snapshotsOf(events);
  const notes: string[] = [];
  if (snapshots.full === 0) {
    notes.push(
      "The start of this recording was not received, so there is no screen to play. A tab left open after its person's recordings were deleted records like this."
    );
  } else {
    if (snapshots.startLost) {
      notes.push(
        "The start of this recording was not received; playback begins where the page was redrawn."
      );
    }
    if (missingChunks > 0) notes.push(missingNote(missingChunks, snapshots.recovered));
  }
  if (truncated) {
    notes.push(
      "Recording truncated: it is longer than one read returns, so playback ends before the session did."
    );
  }
  return notes;
}
