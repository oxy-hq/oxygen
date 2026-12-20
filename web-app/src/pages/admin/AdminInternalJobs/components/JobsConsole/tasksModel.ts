import type { AdminTone } from "@/pages/admin/components/adminTone";
import type { TaskEvent, TaskRow, TaskTransition, TaskTreeNode } from "@/services/api/internalJobs";

/**
 * What the tasks console shows, as pure functions: which tab asks the server for which
 * statuses, how a transition reads, how long things took, and which actions a row offers.
 * The server filters and pages; nothing here narrows a list on the client.
 */

export type TabId = "live" | "waiting" | "running" | "failed" | "dead" | "done" | "cancelled";

export interface TaskTab {
  id: TabId;
  label: string;
  /** The queue statuses the tab asks for. */
  statuses: readonly string[];
}

export const TASK_TABS: readonly TaskTab[] = [
  { id: "live", label: "Live", statuses: ["queued", "claimed"] },
  { id: "waiting", label: "Waiting", statuses: ["queued"] },
  { id: "running", label: "Running", statuses: ["claimed"] },
  { id: "failed", label: "Failed", statuses: ["failed"] },
  { id: "dead", label: "Dead", statuses: ["dead"] },
  { id: "done", label: "Done", statuses: ["completed"] },
  { id: "cancelled", label: "Cancelled", statuses: ["cancelled"] }
];

/** The tab shown when the URL names no status; the server's default view too. */
export const DEFAULT_TAB: TabId = "live";

/** The `status` query value a tab sends; `undefined` (omitted) for Live, the default. */
export function statusParamForTab(id: TabId): string | undefined {
  const tab = TASK_TABS.find((t) => t.id === id);
  return tab && id !== DEFAULT_TAB ? tab.statuses.join(",") : undefined;
}

/** The statuses of a task that has stopped; the others are live. */
const FINISHED_STATUSES: ReadonlySet<string> = new Set([
  "completed",
  "failed",
  "cancelled",
  "dead"
]);

/** True when the `?status=` list names finished statuses only (the time window applies). */
export function isFinishedView(param: string | null | undefined): boolean {
  const list = customStatuses(param);
  return list.length > 0 && list.every((s) => FINISHED_STATUSES.has(s));
}

export type SinceId = "1h" | "24h" | "7d" | "30d";

export const DEFAULT_SINCE: SinceId = "24h";

export const SINCE_OPTIONS: readonly { id: SinceId; label: string }[] = [
  { id: "1h", label: "Last hour" },
  { id: "24h", label: "Last 24 hours" },
  { id: "7d", label: "Last 7 days" },
  { id: "30d", label: "Last 30 days" }
];

/** The window a `?since=` value stands for; an unknown or missing one is the default. */
export function sinceFromParam(param: string | null | undefined): SinceId {
  return SINCE_OPTIONS.find((o) => o.id === param)?.id ?? DEFAULT_SINCE;
}

/**
 * The `since` the request carries: only for a finished view, and omitted at the default
 * (the server's own).
 */
export function sinceForRequest(
  statusParam: string | null | undefined,
  sinceParam: string | null | undefined
): SinceId | undefined {
  const since = sinceFromParam(sinceParam);
  return isFinishedView(statusParam) && since !== DEFAULT_SINCE ? since : undefined;
}

const normalize = (list: readonly string[]): string =>
  list
    .map((s) => s.trim())
    .filter(Boolean)
    .sort()
    .join(",");

/**
 * The tab a `?status=` value stands for. No value is Live. A list no tab stands for
 * (`failed,dead`, from a link that narrows by a failure cause) is `null`: the console
 * shows it as a chip of its own rather than lighting a tab that would not match.
 */
export function tabForStatusParam(param: string | null | undefined): TabId | null {
  const wanted = normalize((param ?? "").split(","));
  if (wanted === "") return DEFAULT_TAB;
  return TASK_TABS.find((t) => normalize(t.statuses) === wanted)?.id ?? null;
}

/** The statuses of a custom `?status=` list, cleaned, for the chip that names them. */
export function customStatuses(param: string | null | undefined): string[] {
  return (param ?? "")
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean);
}

const STATUS_LABEL: Record<string, string> = {
  queued: "Waiting",
  claimed: "Running",
  failed: "Failed",
  dead: "Dead",
  completed: "Done",
  cancelled: "Cancelled"
};

/** A queue status in the words the tabs use; an unknown one is shown as it came. */
export function statusLabel(status: string): string {
  return STATUS_LABEL[status] ?? status;
}

/** What kind of work a task is: the run's kind, else the task's own type. */
export function taskKind(row: Pick<TaskRow, "source_type" | "task_type">): string {
  return row.source_type ?? row.task_type ?? "?";
}

/** Whose work a task is: the workspace's name, else its id, else "system". */
export function tenantName(row: Pick<TaskRow, "workspace_name" | "workspace_id">): string {
  return row.workspace_name ?? row.workspace_id ?? "system";
}

/** `1/3`, and `1/3 · retry 2` once a declared retry was spent. */
export function attemptsLabel(
  row: Pick<TaskRow, "claim_count" | "max_claims" | "retry_attempt">
): string {
  const base = `${row.claim_count}/${row.max_claims}`;
  return row.retry_attempt > 0 ? `${base} · retry ${row.retry_attempt}` : base;
}

/**
 * When a waiting task becomes claimable, if that is still ahead (a retry backoff or a
 * deferral); `null` for any other status or once the time has passed.
 */
export function waitsUntil(
  row: Pick<TaskRow, "queue_status" | "available_at">,
  now: number = Date.now()
): string | null {
  if (row.queue_status !== "queued") return null;
  const at = Date.parse(row.available_at);
  return Number.isFinite(at) && at > now ? row.available_at : null;
}

/** `HH:MM`, 24-hour, in `timeZone` (the browser's when omitted). */
export function formatClock(iso: string, timeZone?: string): string {
  return new Intl.DateTimeFormat("en-GB", {
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
    timeZone
  }).format(new Date(iso));
}

/** A span in words an operator reads at a glance: `640 ms`, `3.2 s`, `41 s`, `2 min 5 s`, `1 h 5 min`. */
export function formatDurationMs(ms: number): string {
  if (ms < 1_000) return `${Math.round(ms)} ms`;
  const secs = ms / 1_000;
  if (secs < 10) return `${secs.toFixed(1)} s`;
  if (secs < 60) return `${Math.round(secs)} s`;
  const totalSecs = Math.round(secs);
  const minutes = Math.floor(totalSecs / 60);
  if (minutes < 60) {
    const rest = totalSecs % 60;
    return rest === 0 ? `${minutes} min` : `${minutes} min ${rest} s`;
  }
  const hours = Math.floor(minutes / 60);
  const restMin = minutes % 60;
  return restMin === 0 ? `${hours} h` : `${hours} h ${restMin} min`;
}

/** `formatDurationMs` for a span in seconds; `null` is "not measured", drawn as a dash. */
export function formatDurationSecs(secs: number | null): string {
  return secs === null ? "—" : formatDurationMs(secs * 1_000);
}

/** The ribbon's "Oldest waiting" tone: quiet under a minute, warn from 60 s, danger from 300 s. */
export function oldestWaitingTone(secs: number | null): "warn" | "danger" | undefined {
  if (secs === null) return undefined;
  if (secs >= 300) return "danger";
  if (secs >= 60) return "warn";
  return undefined;
}

/** How a transition reads, in plain words. */
const EVENT_LABEL: Record<TaskEvent, string> = {
  enqueued: "Queued",
  claimed: "Started",
  completed: "Completed",
  failed: "Failed",
  cancelled: "Cancelled",
  dead_lettered: "Dead-lettered",
  retry_scheduled: "Failed, retry scheduled",
  lost_claim: "Worker stopped responding, requeued",
  released: "Returned by a worker shutting down",
  deferred: "Deferred",
  revived: "Re-enqueued by staff",
  requeued: "Queued again",
  adopted: "Taken over",
  other: "Changed"
};

export function eventLabel(event: TaskEvent): string {
  return EVENT_LABEL[event] ?? EVENT_LABEL.other;
}

/** Colour only for what went wrong; the routine events stay ink, a quiet one muted. */
export function eventTone(event: TaskEvent): AdminTone {
  switch (event) {
    case "dead_lettered":
    case "lost_claim":
      return "danger";
    case "failed":
    case "retry_scheduled":
      return "warn";
    case "cancelled":
    case "released":
    case "other":
      return "muted";
    default:
      return "ok";
  }
}

/**
 * The span a transition carries, worded by what it measures: "waited 3.2 s" on a claim,
 * "ran 41 s" on leaving one. `null` when the server measured nothing.
 */
export function elapsedLabel(t: Pick<TaskTransition, "event" | "elapsed_ms">): string | null {
  if (t.elapsed_ms === null) return null;
  return `${t.event === "claimed" ? "waited" : "ran"} ${formatDurationMs(t.elapsed_ms)}`;
}

export interface TaskActions {
  /** A queued or claimed task's run can be asked to stop. */
  canStop: boolean;
  /** A dead row can be put back on the queue. */
  canReenqueue: boolean;
  canDelete: boolean;
}

/** Which actions a row offers, by its queue status alone. */
export function taskActions(row: Pick<TaskRow, "queue_status">): TaskActions {
  const live = row.queue_status === "queued" || row.queue_status === "claimed";
  const dead = row.queue_status === "dead";
  return { canStop: live, canReenqueue: dead, canDelete: dead };
}

/** The ids among `selected` that are still on screen and satisfy `pick`, in row order. */
export function selectedIds(
  rows: readonly Pick<TaskRow, "task_id" | "queue_status">[],
  selected: ReadonlySet<string>,
  pick: (actions: TaskActions) => boolean
): string[] {
  return rows.filter((r) => selected.has(r.task_id) && pick(taskActions(r))).map((r) => r.task_id);
}

export interface TreeLine {
  node: TaskTreeNode;
  depth: number;
  current: boolean;
}

/**
 * A task tree as an indented list: depth-first from the root, children in the order the
 * server sent them. A node whose parent is not in the list (the tree was cut) is drawn
 * at the top level rather than lost.
 */
export function treeLines(tree: readonly TaskTreeNode[], currentId: string): TreeLine[] {
  const ids = new Set(tree.map((n) => n.task_id));
  const children = new Map<string | null, TaskTreeNode[]>();
  for (const node of tree) {
    const parent = node.parent_task_id && ids.has(node.parent_task_id) ? node.parent_task_id : null;
    children.set(parent, [...(children.get(parent) ?? []), node]);
  }
  const lines: TreeLine[] = [];
  const walk = (parent: string | null, depth: number) => {
    for (const node of children.get(parent) ?? []) {
      lines.push({ node, depth, current: node.task_id === currentId });
      walk(node.task_id, depth + 1);
    }
  };
  walk(null, 0);
  return lines;
}

/** The last characters of an id, enough to tell rows apart. */
export const shortId = (id: string): string => id.slice(-8);

/** A worker id (`local·oxy-worker-6c87bd6bd7-nxhhg·8ee7b1e3`) as its pod name; the full id is the title. */
export const shortWorker = (id: string): string => id.split("·")[1] ?? id;

/** The server counts to this many and stops: a total above it means "more than 10,000". */
export const TOTAL_CAP = 10_000;

/** "50 of 1,836 tasks" once the server counted, "50 of 10,000+ tasks" past the cap, else "50 tasks". */
export function tasksCaption(shown: number, total: number | null): string {
  const n = (x: number) => x.toLocaleString("en-US");
  const noun = (x: number) => `${n(x)} task${x === 1 ? "" : "s"}`;
  if (total === null || total <= shown) return noun(shown);
  if (total > TOTAL_CAP) return `${n(shown)} of ${n(TOTAL_CAP)}+ tasks`;
  return `${n(shown)} of ${noun(total)}`;
}
