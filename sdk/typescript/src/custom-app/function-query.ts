// The page-wide store behind `useFunctionQuery`: one entry per (function name,
// canonical input), shared by every component that asks for it.
//
// What it does, and what it deliberately does not:
//   - In-flight dedupe: two components asking for the same query share one
//     request.
//   - Stale-while-revalidate: a cached value is handed back at once; a stale
//     one is flagged `isStale` and revalidated in the background.
//   - Revalidation is a conditional request (`if-none-match`); a 304 keeps the
//     data and marks it fresh. A platform that does not know the read plane
//     just answers 200 with no etag: the answer is cached in memory for 0
//     seconds (the next mount, focus or invalidation refetches).
//   - MEMORY ONLY. Nothing here touches localStorage, sessionStorage,
//     IndexedDB or the Cache API: a function result is the viewer's data, and
//     the device keeps none of it past the page's life.
//
// React-free so it is unit-tested without a DOM. The hook is `use-function-query.tsx`;
// the invalidation stream is `function-events.ts`.

import { apiErrorFromResponse, OxyApiError } from "./errors";
import { readFunctionSseStream } from "./function-sse";
import {
  FN_ALL_DEPS,
  FN_DEPS_HEADER,
  FN_MAX_AGE_HEADER,
  FN_MODE_HEADER,
  FN_MODE_QUERY,
  FN_NOT_READ_ONLY_ERROR,
  FN_REFRESH_PARAM
} from "./read-plane-wire";
import { newTraceparent, withInvocationIds } from "./traceparent";

/** What a component sees of one query. Replaced, never mutated: `useSyncExternalStore` compares by identity. */
export interface QuerySnapshot {
  data: unknown;
  /** True once any request has succeeded (so `data` may be legitimately `undefined`/`null`). */
  hasData: boolean;
  error: Error | null;
  isFetching: boolean;
  /** A value is held but may be out of date; a revalidation is due or running. */
  isStale: boolean;
}

/** Where a query's requests go. */
export interface QueryRequest {
  fetcher: typeof fetch;
  /** `…/customer-apps/<org>/<slug>/fn/<name>`. */
  url: string;
}

export interface FunctionQueryEntry {
  key: string;
  name: string;
  /** The canonical JSON body sent on every request. */
  body: string;
  req: QueryRequest | null;
  snap: QuerySnapshot;
  /** The last etag, unquoted; null when the platform sent none. */
  etag: string | null;
  /** The result's dependency tags, or "*" (everything, or not told). */
  deps: ReadonlySet<string> | "*";
  maxAgeMs: number;
  freshUntil: number;
  stale: boolean;
  /** Invalidated while a request was in flight: that answer may predate the write. */
  dirty: boolean;
  dirtyRefresh: boolean;
  generation: number;
  inflight: Promise<unknown> | null;
  mounted: number;
  timer: ReturnType<typeof setTimeout> | null;
  listeners: Set<() => void>;
}

const EMPTY: QuerySnapshot = {
  data: undefined,
  hasData: false,
  error: null,
  isFetching: false,
  isStale: false
};

/** Entries kept once nobody uses them, so a re-mount with the same input is instant. */
const MAX_IDLE_ENTRIES = 200;

const entries = new Map<string, FunctionQueryEntry>();

// ── Keys ────────────────────────────────────────────────────────────────────

const isPlainObject = (v: unknown): v is Record<string, unknown> => {
  if (typeof v !== "object" || v === null || Array.isArray(v)) return false;
  const proto = Object.getPrototypeOf(v);
  return proto === Object.prototype || proto === null;
};

/**
 * JSON with object keys in sorted order at every depth, so two inputs that
 * differ only in key order serialize alike. `undefined` is the empty object,
 * as it is on the wire.
 */
export function canonicalJson(value: unknown): string {
  const sorted = (_key: string, v: unknown): unknown => {
    if (!isPlainObject(v)) return v;
    const out: Record<string, unknown> = {};
    for (const k of Object.keys(v).sort()) out[k] = v[k];
    return out;
  };
  return JSON.stringify(value ?? {}, sorted);
}

/**
 * Store key: the function name and the canonical input, joined by a newline.
 * Function names are `[a-z][a-z0-9-]*` (no newline), so the separator never
 * collides with a name.
 */
export function functionQueryKey(name: string, input: unknown): string {
  return `${name}\n${canonicalJson(input)}`;
}

// ── Entries ─────────────────────────────────────────────────────────────────

function pruneIdle(): void {
  if (entries.size <= MAX_IDLE_ENTRIES) return;
  for (const [key, entry] of entries) {
    if (entries.size <= MAX_IDLE_ENTRIES) return;
    if (entry.mounted === 0 && entry.listeners.size === 0 && !entry.inflight) entries.delete(key);
  }
}

/** The entry for a query, created empty on first use. */
export function getFunctionQuery(name: string, input?: unknown): FunctionQueryEntry {
  const key = functionQueryKey(name, input);
  let entry = entries.get(key);
  if (!entry) {
    entry = {
      key,
      name,
      body: canonicalJson(input),
      req: null,
      snap: EMPTY,
      etag: null,
      deps: FN_ALL_DEPS,
      maxAgeMs: 0,
      freshUntil: 0,
      stale: false,
      dirty: false,
      dirtyRefresh: false,
      generation: 0,
      inflight: null,
      mounted: 0,
      timer: null,
      listeners: new Set()
    };
    entries.set(key, entry);
    pruneIdle();
  }
  return entry;
}

function commit(entry: FunctionQueryEntry, patch: Partial<QuerySnapshot>): void {
  entry.snap = { ...entry.snap, ...patch };
  for (const listener of [...entry.listeners]) listener();
}

/** The snapshot `useSyncExternalStore` reads. */
export const getSnapshot = (entry: FunctionQueryEntry): QuerySnapshot => entry.snap;

/** Add a listener (a component rendering the entry). Returns its remover. */
export function subscribeFunctionQuery(
  entry: FunctionQueryEntry,
  listener: () => void
): () => void {
  entry.listeners.add(listener);
  return () => {
    entry.listeners.delete(listener);
  };
}

function forget(entry: FunctionQueryEntry): void {
  if (entry.timer) clearTimeout(entry.timer);
  entry.timer = null;
  entry.generation += 1; // an answer still on its way is for a page that is gone
  entry.inflight = null;
  entry.etag = null;
  entry.deps = "*";
  entry.maxAgeMs = 0;
  entry.freshUntil = 0;
  entry.stale = false;
  entry.dirty = false;
  entry.dirtyRefresh = false;
  commit(entry, { ...EMPTY });
}

// ── Mounting ────────────────────────────────────────────────────────────────

/**
 * A component starts using the entry. A different backend than the data came
 * from (another app, another identity) drops the data first. Returns the
 * unmount, and fetches when nothing fresh is held.
 */
export function mountFunctionQuery(entry: FunctionQueryEntry, req: QueryRequest): () => void {
  if (entry.req && entry.req.url !== req.url) forget(entry);
  entry.req = req;
  entry.mounted += 1;
  if (!entry.snap.hasData || entry.stale || Date.now() >= entry.freshUntil) {
    if (entry.snap.hasData && !entry.stale) markStale(entry);
    revalidateQuietly(entry, false);
  } else {
    armTimer(entry);
  }
  return () => {
    entry.mounted -= 1;
    if (entry.mounted === 0 && entry.timer) {
      clearTimeout(entry.timer);
      entry.timer = null;
    }
  };
}

function markStale(entry: FunctionQueryEntry): void {
  if (!entry.snap.hasData) return;
  entry.stale = true;
  if (!entry.snap.isStale) commit(entry, { isStale: true });
}

/** While mounted, a result with a freshness window revalidates when it ends. */
function armTimer(entry: FunctionQueryEntry): void {
  if (entry.timer) clearTimeout(entry.timer);
  entry.timer = null;
  if (entry.mounted === 0 || entry.maxAgeMs <= 0 || !entry.snap.hasData || entry.stale) return;
  entry.timer = setTimeout(
    () => {
      entry.timer = null;
      markStale(entry);
      if (entry.mounted > 0) revalidateQuietly(entry, false);
    },
    Math.max(0, entry.freshUntil - Date.now())
  );
}

// ── Requests ────────────────────────────────────────────────────────────────

const unquote = (etag: string): string => etag.replace(/^W\//, "").replace(/^"|"$/g, "");

function parseDeps(header: string | null | undefined): ReadonlySet<string> | "*" {
  if (header === null || header === undefined) return "*";
  const tags = header
    .split(",")
    .map((t) => t.trim())
    .filter(Boolean);
  return tags.includes(FN_ALL_DEPS) ? "*" : new Set(tags);
}

function parseMaxAgeMs(header: string | null | undefined): number | undefined {
  if (header === null || header === undefined) return undefined;
  const secs = Number.parseInt(header, 10);
  return Number.isFinite(secs) && secs > 0 ? secs * 1000 : 0;
}

/** The error for a 409 `FunctionNotReadOnly`, in words that name the fix. */
function notReadOnly(name: string): OxyApiError {
  return new OxyApiError({
    status: 409,
    code: FN_NOT_READ_ONLY_ERROR,
    message: `useFunctionQuery("${name}"): the function is not marked readOnly, so it cannot be read through a query.`,
    hint: `Add "readOnly": true to functions.${name} in oxy-app.json (only if it never writes or sends), or call it with useFunction.`
  });
}

async function failureFor(
  entry: FunctionQueryEntry,
  resp: Response,
  trace: string,
  rid: string | null
) {
  if (resp.status === 409) {
    const peek = await resp
      .clone()
      .json()
      .catch(() => null);
    const named = isPlainObject(peek) && [peek.error, peek.code].includes(FN_NOT_READ_ONLY_ERROR);
    if (named) {
      return withInvocationIds(notReadOnly(entry.name), trace, rid);
    }
  }
  return withInvocationIds(await apiErrorFromResponse(resp), trace, rid);
}

/** One request; resolves to the value, or `NOT_MODIFIED` for a 304. */
const NOT_MODIFIED = Symbol("not-modified");

/**
 * One request. A query carries `x-oxy-fn-mode` (which is what makes the
 * platform refuse a function that is not `readOnly`) and `if-none-match`. On a
 * cross-origin backend (`backendUrl`) those are preflighted, and a backend
 * whose CORS rules do not list them fails the request before it is sent with a
 * bare network error; the page cannot tell that from being offline, so the
 * error keeps its own words and names the headers. The request is never
 * repeated without the mode header, since that would run the function as an
 * ordinary call, writes included.
 */
async function post(entry: FunctionQueryEntry, req: QueryRequest, url: string, trace: string) {
  const headers: Record<string, string> = {
    "content-type": "application/json",
    accept: "text/event-stream",
    traceparent: trace,
    [FN_MODE_HEADER]: FN_MODE_QUERY
  };
  if (entry.etag && entry.snap.hasData) headers["if-none-match"] = `"${entry.etag}"`;
  try {
    return await req.fetcher(url, { method: "POST", headers, body: entry.body });
  } catch (err) {
    if (!(err instanceof TypeError)) throw err;
    const hint =
      `If this app's backend is on another origin (backendUrl), its CORS rules must allow the request headers ${FN_MODE_HEADER} and if-none-match ` +
      "and expose etag, x-oxy-fn-deps, x-oxy-fn-max-age and x-oxy-fn-invalidated; useFunction needs none of them.";
    throw Object.assign(new Error(`useFunctionQuery("${entry.name}"): ${err.message}. ${hint}`), {
      cause: err
    });
  }
}

async function send(entry: FunctionQueryEntry, refresh: boolean) {
  const req = entry.req;
  if (!req) throw new Error(`useFunctionQuery("${entry.name}") has no backend to ask`);
  const trace = newTraceparent();
  const url = refresh ? `${req.url}?${FN_REFRESH_PARAM}` : req.url;
  const resp = await post(entry, req, url, trace.header);
  const requestId = resp.headers?.get?.("x-oxy-request-id") ?? null;
  const h = (name: string) => resp.headers?.get?.(name) ?? null;
  if (resp.status === 304) {
    if (!entry.snap.hasData) throw new Error(`"${entry.name}" answered 304 with nothing cached`);
    return { kind: NOT_MODIFIED, deps: h(FN_DEPS_HEADER), maxAge: h(FN_MAX_AGE_HEADER) } as const;
  }
  if (!resp.ok) throw await failureFor(entry, resp, trace.traceId, requestId);
  try {
    const result = await readFunctionSseStream<unknown>(resp);
    const etag = h("etag");
    return {
      kind: "value",
      value: result.value,
      etag: etag ? unquote(etag) : null,
      deps: h(FN_DEPS_HEADER),
      maxAge: h(FN_MAX_AGE_HEADER)
    } as const;
  } catch (err) {
    throw withInvocationIds(err, trace.traceId, requestId);
  }
}

function settle(entry: FunctionQueryEntry, outcome: Awaited<ReturnType<typeof send>>): void {
  const maxAge = parseMaxAgeMs(outcome.maxAge);
  if (outcome.kind === "value") {
    entry.etag = outcome.etag;
    entry.deps = parseDeps(outcome.deps);
    entry.maxAgeMs = maxAge ?? 0;
  } else {
    if (outcome.deps !== null) entry.deps = parseDeps(outcome.deps);
    if (maxAge !== undefined) entry.maxAgeMs = maxAge;
  }
  entry.freshUntil = Date.now() + entry.maxAgeMs;
  const again = entry.dirty;
  const refresh = entry.dirtyRefresh;
  entry.dirty = false;
  entry.dirtyRefresh = false;
  entry.stale = again;
  commit(entry, {
    ...(outcome.kind === "value" ? { data: outcome.value, hasData: true } : {}),
    error: null,
    isFetching: false,
    isStale: again
  });
  armTimer(entry);
  if (again && entry.mounted > 0) revalidateQuietly(entry, refresh);
}

/**
 * Fetch the entry now (a conditional request when an etag is held). Joins the
 * request already in flight unless `refresh`, which asks the platform to run
 * the function again (`?refresh`) and supersedes any answer still on its way.
 */
export function revalidateFunctionQuery(
  entry: FunctionQueryEntry,
  refresh = false
): Promise<unknown> {
  if (entry.inflight && !refresh) return entry.inflight;
  const generation = ++entry.generation;
  commit(entry, { isFetching: true });
  // The request is over once its answer is in: clear the slot before settling,
  // so a revalidation that settling asks for is a new request, not this one.
  let tracked: Promise<unknown> | null = null;
  const done = () => {
    if (entry.inflight === tracked) entry.inflight = null;
  };
  const run = send(entry, refresh).then(
    (outcome) => {
      done();
      if (generation === entry.generation) settle(entry, outcome);
      return entry.snap.data;
    },
    (err: unknown) => {
      done();
      const error = err instanceof Error ? err : new Error(String(err));
      if (generation === entry.generation) commit(entry, { error, isFetching: false });
      throw error;
    }
  );
  tracked = run;
  entry.inflight = run;
  return run;
}

function revalidateQuietly(entry: FunctionQueryEntry, refresh: boolean): void {
  revalidateFunctionQuery(entry, refresh).catch(() => {
    // The error is on the snapshot, where the component reads it.
  });
}

// ── Invalidation ────────────────────────────────────────────────────────────

/** Which results a write or an event makes stale. */
export interface Invalidation {
  tags: readonly string[];
  all: boolean;
}

function invalidateEntry(entry: FunctionQueryEntry, refresh: boolean): void {
  if (entry.inflight) {
    entry.dirty = true;
    entry.dirtyRefresh = entry.dirtyRefresh || refresh;
  }
  markStale(entry);
  if (entry.mounted > 0 && !entry.inflight) revalidateQuietly(entry, refresh);
}

/**
 * Mark stale every entry whose dependency tags meet `inv.tags` (all of them
 * for `inv.all`, and any whose dependencies are `*` or were not told), and
 * revalidate the mounted ones. `refresh` is for our own writes (read-your-
 * writes): the platform may not have heard of the write yet.
 */
export function applyInvalidation(inv: Invalidation, refresh = false): void {
  for (const entry of entries.values()) {
    const deps = entry.deps;
    const hit = inv.all || deps === "*" || inv.tags.some((t) => deps.has(t));
    if (hit && (entry.snap.hasData || entry.inflight || entry.snap.error))
      invalidateEntry(entry, refresh);
  }
}

/** Ask again for every mounted query whose last request failed and left it with nothing. */
export function retryFailedFunctionQueries(): void {
  for (const entry of entries.values()) {
    if (entry.mounted > 0 && !entry.snap.hasData && entry.snap.error && !entry.inflight) {
      revalidateQuietly(entry, false);
    }
  }
}

/** Everything may be stale (the stream may have missed something). */
export function resetFunctionQueries(): void {
  applyInvalidation({ tags: [], all: true });
}

/** Parse an `x-oxy-fn-invalidated` value and apply it as a write of our own. */
export function applyInvalidatedHeader(header: string | null | undefined): void {
  if (!header) return;
  const tags = header
    .split(",")
    .map((t) => t.trim())
    .filter(Boolean);
  if (tags.length === 0) return;
  applyInvalidation({ tags, all: tags.includes(FN_ALL_DEPS) }, true);
}

/** Revalidate every mounted entry (the page was refocused and no stream is telling us). */
export function revalidateMountedFunctionQueries(): void {
  for (const entry of entries.values()) {
    if (entry.mounted > 0) {
      markStale(entry);
      revalidateQuietly(entry, false);
    }
  }
}

/**
 * Forget every held result: unmounted entries are dropped, mounted ones
 * refetch. For a sign-out or an identity change, so one viewer's data is not
 * shown to the next.
 */
export function clearFunctionQueries(): void {
  for (const [key, entry] of entries) {
    forget(entry);
    if (entry.mounted === 0) entries.delete(key);
    else revalidateQuietly(entry, false);
  }
}

/** Test-only: drop every entry without notifying. */
export function __resetFunctionQueries(): void {
  for (const entry of entries.values()) if (entry.timer) clearTimeout(entry.timer);
  entries.clear();
}
