// One shared `EventSource` to `<app>/__oxy/fn-events` per page.
//
// Opened lazily when the first `useFunctionQuery` mounts, closed when the
// last unmounts. The platform tells the page which dependency tags changed
// (`invalidate`) or that it may have missed some (`reset`); the store marks
// the matching results stale and revalidates the mounted ones.
//
// Reconnects with backoff. A platform that does not have the stream answers
// 404: events are then switched off for the page, quietly, and the queries
// fall back to revalidating on mount and when the window regains focus.

import {
  applyInvalidation,
  resetFunctionQueries,
  retryFailedFunctionQueries,
  revalidateMountedFunctionQueries
} from "./function-query";
import { FN_EVENT_INVALIDATE, FN_EVENT_OPEN, FN_EVENT_RESET } from "./read-plane-wire";

/** Where the stream stands: `disabled` means the platform has none (or this browser cannot). */
export type FunctionEventsState = "idle" | "connecting" | "live" | "disabled";

const BACKOFF_FIRST_MS = 1000;
const BACKOFF_MAX_MS = 30_000;

let refs = 0;
let state: FunctionEventsState = "idle";
let source: EventSource | null = null;
let timer: ReturnType<typeof setTimeout> | null = null;
let attempt = 0;
let everOpened = false;
let missed = false;
let probeAbort: AbortController | null = null;
// Bumped by every connect and close: a probe or timer started by an earlier
// connection must not act on a later one.
let session = 0;
// The stream was closed with results held: what it carried meanwhile is lost.
let gap = false;
let closeTimer: ReturnType<typeof setTimeout> | null = null;
let teardownFocus: (() => void) | null = null;

export const functionEventsState = (): FunctionEventsState => state;

function onFocus(): void {
  retryFailedFunctionQueries(); // a failed first request is not told about by the stream
  // With the stream live there is nothing to catch up on; without it a
  // refocused page cannot know what changed while it was away.
  if (state !== "live") revalidateMountedFunctionQueries();
}

function watchFocus(): () => void {
  if (typeof window === "undefined") return () => {};
  const visible = () => {
    if (document.visibilityState === "visible") onFocus();
  };
  window.addEventListener("focus", onFocus);
  document.addEventListener("visibilitychange", visible);
  return () => {
    window.removeEventListener("focus", onFocus);
    document.removeEventListener("visibilitychange", visible);
  };
}

function live(): void {
  attempt = 0;
  everOpened = true;
  state = "live";
  if (missed || gap) {
    missed = false;
    gap = false;
    resetFunctionQueries();
  }
}

function onInvalidate(raw: unknown): void {
  try {
    const data = JSON.parse(String(raw)) as { tags?: unknown; all?: unknown };
    const tags = Array.isArray(data.tags) ? data.tags.filter((t) => typeof t === "string") : [];
    applyInvalidation({ tags, all: data.all === true });
  } catch {
    // A frame we cannot read may have been a change: treat it as a reset.
    resetFunctionQueries();
  }
}

/** Does this answer to a plain GET mean the platform has no stream? */
const hasNoStream = (resp: Response): boolean =>
  resp.status === 404 ||
  resp.status === 405 ||
  resp.status === 501 ||
  (resp.ok && !(resp.headers.get("content-type") ?? "").includes("text/event-stream"));

function scheduleReconnect(url: string, mine: number): void {
  const base = Math.min(BACKOFF_MAX_MS, BACKOFF_FIRST_MS * 2 ** attempt);
  attempt += 1;
  state = "connecting";
  timer = setTimeout(
    () => {
      timer = null;
      if (refs > 0 && mine === session) connect(url);
    },
    base * (0.5 + Math.random() / 2)
  );
}

/** Before the stream has ever opened, ask once whether it exists: an EventSource cannot say 404. */
async function lost(url: string, mine: number): Promise<void> {
  if (!everOpened) {
    const probe = new AbortController();
    probeAbort = probe;
    try {
      // Ask the way the EventSource asks (same URL, same origin rules): an app
      // on a cross-origin backend reaches a different place through its fetcher.
      const resp = await fetch(url, {
        credentials: "include",
        method: "GET",
        headers: { accept: "text/event-stream" },
        signal: probe.signal
      });
      probe.abort();
      if (mine !== session) return;
      if (hasNoStream(resp)) {
        state = "disabled";
        return;
      }
    } catch {
      // Offline or aborted: retry below.
    } finally {
      if (probeAbort === probe) probeAbort = null;
    }
  }
  if (mine === session && refs > 0 && state !== "disabled") scheduleReconnect(url, mine);
}

function connect(url: string): void {
  if (typeof EventSource === "undefined") {
    state = "disabled";
    return;
  }
  source?.close();
  if (timer) clearTimeout(timer);
  timer = null;
  session += 1;
  const mine = session;
  state = "connecting";
  const es = new EventSource(url, { withCredentials: true });
  source = es;
  es.addEventListener(FN_EVENT_OPEN, live);
  es.addEventListener(FN_EVENT_INVALIDATE, (e) => onInvalidate((e as MessageEvent).data));
  es.addEventListener(FN_EVENT_RESET, resetFunctionQueries);
  es.onerror = () => {
    es.close();
    if (mine !== session) return;
    if (source === es) source = null;
    missed = true; // whatever happened while we were away
    void lost(url, mine);
  };
}

/**
 * A `useFunctionQuery` mounts. The first one opens the stream (to `url`, probed
 * with a plain GET if it cannot be opened); the returned function releases it.
 */
export function retainFunctionEvents(url: string): () => void {
  refs += 1;
  if (closeTimer) {
    // Released and retaken in the same breath (an input changed): keep the stream.
    clearTimeout(closeTimer);
    closeTimer = null;
  } else if (refs === 1) {
    teardownFocus = watchFocus();
    if (state !== "disabled") connect(url);
  }
  let released = false;
  return () => {
    if (released) return;
    released = true;
    refs -= 1;
    if (refs > 0) return;
    // A short grace: an effect that re-runs releases then retains at once.
    closeTimer = setTimeout(() => {
      closeTimer = null;
      if (refs > 0) return;
      teardownFocus?.();
      teardownFocus = null;
      close();
    }, 0);
  };
}

function close(): void {
  session += 1;
  gap = true; // results may be held; the next stream starts with a reset
  source?.close();
  source = null;
  if (timer) clearTimeout(timer);
  timer = null;
  probeAbort?.abort();
  probeAbort = null;
  attempt = 0;
  missed = false;
  everOpened = false;
  if (state !== "disabled") state = "idle";
}

/** Test-only: forget everything, `disabled` included. */
export function __resetFunctionEvents(): void {
  refs = 0;
  if (closeTimer) clearTimeout(closeTimer);
  closeTimer = null;
  teardownFocus?.();
  teardownFocus = null;
  close();
  gap = false;
  state = "idle";
}
