// First-screen data that arrives with the page, and the record of which queries
// the first screen made, so the platform can ask for them before the bundle runs.
//
// The platform's runtime script may fire one streamed request before this
// bundle parses and expose the answers on `window.__OXY_BOOT__`. A hook asks
// `claimBoot(id)` before it fetches. Separately, the queries hooks start in the
// first seconds are written to localStorage (text and params only, never rows)
// for the script to read on the next load.
//
// Result rows are never kept anywhere beyond the in-memory query cache. If a
// persisted last-known layer is added later, `resolveBoot` is the one place it
// plugs in.

export type BootResult = { status: number; body: unknown };

interface OxyBoot {
  v: number;
  get(id: string): Promise<BootResult> | undefined;
  done?: Promise<void>;
}

export type BootQueryKind = "query" | "semantic";

export interface BootQueryEntry {
  id: string;
  kind: BootQueryKind;
  /** The exact JSON body the hook POSTs. */
  body: unknown;
}

export const BOOT_RECORD_WINDOW_MS = 3000;
export const BOOT_RECORD_MAX = 12;
/** How long a hook waits for the page's boot answer before it fetches itself. */
export const BOOT_WAIT_MS = 5000;
/** The ceiling when `done` bounds the wait: only a stream that never ends reaches it. */
export const BOOT_STALL_MS = 60_000;
export const BOOT_READY_MARK = "oxy-data-ready";

/** The id a semantic query is known by: the project and the exact request body. */
export function semanticQueryKey(projectId: string, body: unknown): string {
  return `semantic\u0000${projectId}\u0000${JSON.stringify(body)}`;
}

const pending = new Map<string, Promise<BootResult | undefined>>();
const consumed = new Set<string>();

function bootGlobal(): OxyBoot | undefined {
  const b = (globalThis as { __OXY_BOOT__?: OxyBoot }).__OXY_BOOT__;
  return b && b.v === 1 && typeof b.get === "function" ? b : undefined;
}

/** The result the page's boot request holds for `id`, if any. The single seam for later layers. */
function resolveBoot(id: string): Promise<BootResult> | undefined {
  try {
    return bootGlobal()?.get(id);
  } catch {
    return undefined;
  }
}

/**
 * `raw`, or undefined once it has not answered in `BOOT_WAIT_MS` or the boot
 * request is done (after a turn, for an answer already on its way) without it.
 * A late answer is ignored.
 */
function boundedWait(raw: Promise<BootResult>): Promise<BootResult | undefined> {
  return new Promise((resolve) => {
    let done: Promise<void> | undefined;
    try {
      done = bootGlobal()?.done;
    } catch {
      done = undefined;
    }
    const hasDone = typeof done?.then === "function";
    const timers: ReturnType<typeof setTimeout>[] = [
      setTimeout(() => resolve(undefined), hasDone ? BOOT_STALL_MS : BOOT_WAIT_MS)
    ];
    const finish = (r: BootResult | undefined) => {
      for (const t of timers) clearTimeout(t);
      resolve(r);
    };
    raw.then(finish, () => finish(undefined));
    const ended = () => timers.push(setTimeout(() => finish(undefined), 0));
    if (hasDone) done?.then(ended, ended);
  });
}

/**
 * The 2xx boot result for `id`, or undefined when there is none, it was not a
 * 2xx, or it rejected: the caller then fetches as if boot were absent. A result
 * is handed out once; hooks asking while it is still pending share it.
 */
export function claimBoot(id: string): Promise<BootResult | undefined> {
  const shared = pending.get(id);
  if (shared) return shared;
  if (consumed.has(id)) return Promise.resolve(undefined);
  const raw = resolveBoot(id);
  if (!raw) return Promise.resolve(undefined);
  consumed.add(id);
  const p = boundedWait(raw)
    .then((r) => (r && r.status >= 200 && r.status < 300 ? r : undefined))
    .catch(() => undefined)
    .finally(() => pending.delete(id));
  pending.set(id, p);
  return p;
}

// ── recording the first screen ──────────────────────────────────────────────

interface Recorded extends BootQueryEntry {
  projectId: string;
}

let recorded: Recorded[] = [];
let recordedIds = new Set<string>();
let settles: Promise<unknown>[] = [];
let pathname = "";
let windowTimer: ReturnType<typeof setTimeout> | undefined;
let windowClosed = false;
let readyMarked = false;

function storageKey(projectId: string, path: string): string {
  return `oxy-boot:${projectId}:${path}`;
}

function writeRecord(): void {
  const byProject = new Map<string, BootQueryEntry[]>();
  for (const { projectId, id, kind, body } of recorded) {
    const list = byProject.get(projectId) ?? [];
    list.push({ id, kind, body });
    byProject.set(projectId, list);
  }
  try {
    for (const [projectId, queries] of byProject) {
      localStorage.setItem(storageKey(projectId, pathname), JSON.stringify({ v: 1, queries }));
    }
  } catch {
    // Storage unavailable or full: the next load simply has no first-screen set.
  }
}

function markWhenSettled(): void {
  if (readyMarked || settles.length === 0) return;
  readyMarked = true;
  void Promise.allSettled(settles).then(() => {
    try {
      performance.mark(BOOT_READY_MARK);
    } catch {
      // No Performance API here.
    }
  });
}

function closeWindow(): void {
  windowClosed = true;
  writeRecord();
  markWhenSettled();
}

/**
 * Note a query a hook started: its id, kind and request body, and the promise
 * of its answer. Only the first `BOOT_RECORD_WINDOW_MS` after the first call
 * counts; the set is written once, when it ends. Never pass a disabled hook's query.
 */
export function noteQuery(projectId: string, entry: BootQueryEntry, settled: Promise<unknown>) {
  if (windowClosed) return;
  if (windowTimer === undefined) {
    pathname = typeof location !== "undefined" ? location.pathname : "";
    windowTimer = setTimeout(closeWindow, BOOT_RECORD_WINDOW_MS);
  }
  if (recordedIds.has(entry.id) || recorded.length >= BOOT_RECORD_MAX) return;
  recordedIds.add(entry.id);
  recorded.push({ ...entry, projectId });
  settles.push(settled.catch(() => undefined));
}

/** Test-only: reset module state between tests. */
export function __resetBootStore(): void {
  pending.clear();
  consumed.clear();
  recorded = [];
  recordedIds = new Set();
  settles = [];
  pathname = "";
  if (windowTimer !== undefined) clearTimeout(windowTimer);
  windowTimer = undefined;
  windowClosed = false;
  readyMarked = false;
}
