import type { AdminTone } from "@/pages/admin/components/adminTone";
import {
  WORKER_LIVENESS_LABEL,
  type WorkerLiveness
} from "@/pages/admin/components/workerLiveness";
import type { WorkerDto, WorkerState } from "@/services/api/internalJobs";
import { formatDurationMs } from "../JobsConsole/tasksModel";

/**
 * The worker fleet as pure functions. The registry's `state` is the truth about a worker;
 * the claim-age inference (`fleetLiveness`) only describes a worker with no registry row.
 */

export interface WorkerStatus {
  label: string;
  tone: AdminTone;
  /** One quiet line beside the label, when there is something to add. */
  note: string | null;
}

/** A worker with no registry state (an older deployment's rows) is `unregistered`. */
export const stateOf = (w: Pick<WorkerDto, "state">): WorkerState => w.state ?? "unregistered";

/** `3 min ago`: the gap since `iso`, or `null` when it is unknown or in the future. */
export function agoLabel(iso: string | null | undefined, now: number = Date.now()): string | null {
  if (!iso) return null;
  const ms = now - Date.parse(iso);
  if (!Number.isFinite(ms) || ms < 0) return null;
  // Whole minutes once past one, so "3 min ago" does not flicker through seconds.
  return `${formatDurationMs(ms < 60_000 ? ms : Math.floor(ms / 60_000) * 60_000)} ago`;
}

/** The state word, its tone, and what it adds. `liveness` is the claim-age inference. */
export function workerStatus(
  w: WorkerDto,
  liveness: WorkerLiveness,
  now: number = Date.now()
): WorkerStatus {
  switch (stateOf(w)) {
    case "live":
      return { label: "Live", tone: "ok", note: null };
    case "lost": {
      const gap = agoLabel(w.last_seen_at, now);
      return {
        label: "Lost",
        tone: "danger",
        note: gap ? `stopped heartbeating ${gap}` : "stopped heartbeating"
      };
    }
    case "stopped":
      return { label: "Stopped", tone: "muted", note: agoLabel(w.stopped_at, now) };
    case "unregistered":
      return {
        label: "No heartbeat data",
        tone: "muted",
        note: `by claims: ${WORKER_LIVENESS_LABEL[liveness].toLowerCase()}`
      };
  }
}

/** Inflight against capacity as 0..100, or `null` when the worker did not say its capacity. */
export function loadPercent(w: Pick<WorkerDto, "inflight_count" | "max_inflight">): number | null {
  if (!w.max_inflight || w.max_inflight <= 0) return null;
  return Math.min(100, Math.max(0, (w.inflight_count / w.max_inflight) * 100));
}

/**
 * The versions the live workers run, when they disagree: a rollout in progress, or stuck.
 * Empty when they agree (or none reports one). Stopped and lost workers are history.
 */
export function mixedVersions(workers: readonly WorkerDto[]): string[] {
  const versions = new Set<string>();
  for (const w of workers) if (stateOf(w) === "live" && w.version) versions.add(w.version);
  return versions.size > 1 ? [...versions].sort() : [];
}

const RANK: Record<WorkerState, number> = { lost: 0, live: 1, unregistered: 2, stopped: 3 };

const seenAt = (w: WorkerDto): number => Date.parse(w.last_seen_at ?? w.last_claim_at ?? "") || 0;

/**
 * Workers worth looking at first (lost, then live, then those with no registry row),
 * most recently seen first; the stopped ones apart, to sit behind a toggle.
 */
export function splitFleet(workers: readonly WorkerDto[]): {
  active: WorkerDto[];
  stopped: WorkerDto[];
} {
  const sorted = [...workers].sort(
    (a, b) =>
      RANK[stateOf(a)] - RANK[stateOf(b)] ||
      seenAt(b) - seenAt(a) ||
      a.worker_id.localeCompare(b.worker_id)
  );
  return {
    active: sorted.filter((w) => stateOf(w) !== "stopped"),
    stopped: sorted.filter((w) => stateOf(w) === "stopped")
  };
}
