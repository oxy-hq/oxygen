import { useMemo, useRef } from "react";
import useActiveRuns from "@/hooks/api/coordinator/useActiveRuns";
import useRunHistory from "@/hooks/api/coordinator/useRunHistory";
import { useSchedules } from "@/hooks/api/schedules/useSchedules";
import type { RunHistoryResponse } from "@/services/api/coordinator";
import type { Schedule } from "@/types/schedule";
import {
  isSystemDaemonSchedule,
  type JobType,
  rangeMs,
  type TimeRange,
  targetKindToJobType
} from "../components/constants";
import type { JobTypeChoice } from "../components/Filters";
import { mergeRuns, type NormalizedRun } from "../components/runModel";
import { cronNextRuns, parseIntervalSeconds } from "../components/utils";

export interface OverviewMetrics {
  activeJobs: number;
  runsInWindow: number;
  /** done / (done + failed), as a 0–100 integer; null when no terminal runs. */
  successRate: number | null;
  failed: number;
  runningNow: number;
}

/**
 * One slot a schedule was expected to fire in the visible window that we
 * cannot match to any actual run — the "missing run" indicator. Surfaced on
 * the timeline as hollow dashed markers in the appropriate type lane.
 */
export interface MissingSlot {
  scheduleId: string;
  scheduleName: string;
  jobType: JobType;
  atMs: number;
}

/** Match tolerance for "actual fired close enough to the expected slot". */
const MATCH_TOLERANCE_MS = 90 * 1000;
/** Cap expected-slot enumeration per schedule so a 1-minute cron doesn't
 *  generate 10k markers on a 7d window. */
const MAX_EXPECTED_PER_SCHEDULE = 500;

/** Derives every Overview surface from the coordinator + schedules queries. */
export const useOverviewModel = (range: TimeRange, typeFilter: JobTypeChoice) => {
  const active = useActiveRuns();
  // A wide page-1 window — the Overview filters down by time client-side.
  const history = useRunHistory({ limit: 200, offset: 0 });
  const schedules = useSchedules();

  // Bucket to minute resolution so these values only change once per minute,
  // preventing missingSlots from recomputing on every render.
  const nowMs = Math.floor(Date.now() / 60_000) * 60_000;
  const windowStartMs = nowMs - rangeMs(range);

  const runs = useMemo<NormalizedRun[]>(() => {
    const merged = mergeRuns(active.data?.runs ?? [], history.data?.runs ?? []);
    return merged.filter((r) => {
      if (new Date(r.startedAt).getTime() < windowStartMs) return false;
      if (typeFilter !== "all" && r.jobType !== typeFilter) return false;
      return true;
    });
  }, [active.data, history.data, windowStartMs, typeFilter]);

  // Cache per-schedule expected occurrences keyed on (id, cron_expr, timezone,
  // fromMs) so a sparse cron (e.g. monthly) doesn't re-walk 528k iterations
  // when only an unrelated schedule changes.
  const expectedCacheRef = useRef<SlotCache>(new Map());

  const missingSlots = useMemo<MissingSlot[]>(() => {
    if (!history.data) return [];
    return findMissingSlots({
      schedules: schedules.data ?? [],
      runs: mergeRuns(active.data?.runs ?? [], history.data.runs),
      typeFilter,
      fromMs: Math.max(windowStartMs, coverageStartMs(history.data)),
      nowMs,
      cache: expectedCacheRef.current
    });
  }, [active.data, history.data, schedules.data, typeFilter, windowStartMs, nowMs]);

  const metrics = useMemo<OverviewMetrics>(() => {
    const done = runs.filter((r) => r.status === "done").length;
    const failed = runs.filter((r) => r.status === "failed").length;
    const terminal = done + failed;
    const enabledJobs = (schedules.data ?? []).filter(
      (s) => s.enabled && !isSystemDaemonSchedule(s) && inType(s, typeFilter)
    ).length;
    return {
      activeJobs: enabledJobs,
      runsInWindow: runs.length,
      successRate: terminal > 0 ? Math.round((done / terminal) * 100) : null,
      failed,
      runningNow: runs.filter((r) => r.live).length
    };
  }, [runs, schedules.data, typeFilter]);

  return {
    runs,
    missingSlots,
    metrics,
    isPending: history.isPending,
    error: history.error,
    // TanStack refetches resolve with the error rather than rejecting; a failed
    // reload shows through each query's own `error`.
    refetch: () => {
      void active.refetch();
      void history.refetch();
      void schedules.refetch();
    }
  };
};

type SlotCache = Map<string, { key: string; occurrences: number[] }>;

/** Whether a schedule is of the job type the Overview is filtered to. */
const inType = (s: Schedule, typeFilter: JobTypeChoice): boolean =>
  typeFilter === "all" || targetKindToJobType(s.target_kind) === typeFilter;

/**
 * The earliest instant the fetched runs speak for. The Overview reads one page
 * of history, and the backend clamps `limit` to 200: once `total` says the page
 * is truncated, a slot older than its oldest run may have a run the page never
 * fetched — unknown, not missed.
 */
const coverageStartMs = (page: RunHistoryResponse): number => {
  if (page.runs.length === 0 || page.runs.length >= page.total) return Number.NEGATIVE_INFINITY;
  const oldest = Math.min(...page.runs.map((r) => new Date(r.created_at).getTime()));
  return oldest + MATCH_TOLERANCE_MS;
};

/** Expected cron slots of one schedule in (fromMs, nowMs], cached per schedule. */
const cronSlots = (s: Schedule, fromMs: number, nowMs: number, cache: SlotCache): number[] => {
  const key = `${s.cron_expr}|${s.timezone}|${fromMs}`;
  let cached = cache.get(s.id);
  if (!cached || cached.key !== key) {
    const runs = cronNextRuns(s.cron_expr, s.timezone, MAX_EXPECTED_PER_SCHEDULE, new Date(fromMs));
    cached = { key, occurrences: runs.map((d) => d.getTime()) };
    cache.set(s.id, cached);
  }
  return cached.occurrences.filter((t) => t <= nowMs);
};

/**
 * Missed slots of an `@interval:<secs>` schedule. The backend fires one N
 * seconds after its last fire (`next_after`, agentic runtime `schedules.rs`),
 * so the cadence has no wall-clock phase to lay a grid on: a slot is missing
 * only where the gap from one fire (or `fromMs`) to the next (or now) outruns
 * the interval.
 */
const intervalMisses = (fires: number[], intervalMs: number, fromMs: number, nowMs: number) => {
  const out: number[] = [];
  let anchor = fromMs;
  for (const next of [...fires.filter((t) => t > fromMs && t <= nowMs), nowMs]) {
    for (let t = anchor + intervalMs; t < next - MATCH_TOLERANCE_MS; t += intervalMs) {
      if (out.length >= MAX_EXPECTED_PER_SCHEDULE) return out;
      out.push(t);
    }
    anchor = next;
  }
  return out;
};

/** Bucket run start times by schedule id, sorted ascending per bucket. */
const firesBySchedule = (runs: NormalizedRun[]): Map<string, number[]> => {
  const out = new Map<string, number[]>();
  for (const r of runs) {
    if (!r.scheduleId) continue;
    const bucket = out.get(r.scheduleId) ?? [];
    bucket.push(new Date(r.startedAt).getTime());
    out.set(r.scheduleId, bucket);
  }
  for (const b of out.values()) b.sort((a, b) => a - b);
  return out;
};

const missedSlotTimes = (
  s: Schedule,
  fires: number[],
  fromMs: number,
  nowMs: number,
  cache: SlotCache
): number[] => {
  const intervalSecs = parseIntervalSeconds(s.cron_expr);
  if (intervalSecs !== null) return intervalMisses(fires, intervalSecs * 1000, fromMs, nowMs);
  return cronSlots(s, fromMs, nowMs, cache).filter(
    (t) => !hasMatchWithin(fires, t, MATCH_TOLERANCE_MS)
  );
};

/** Every slot an enabled schedule was due in (fromMs, nowMs] with no run to show
 *  for it. A slot before the schedule existed is not one. */
const findMissingSlots = (input: {
  schedules: Schedule[];
  runs: NormalizedRun[];
  typeFilter: JobTypeChoice;
  fromMs: number;
  nowMs: number;
  cache: SlotCache;
}): MissingSlot[] => {
  const fires = firesBySchedule(input.runs);
  const out: MissingSlot[] = [];
  for (const s of input.schedules) {
    // A system daemon's runs are never fetched here, so its slots cannot be judged.
    if (!s.enabled || isSystemDaemonSchedule(s)) continue;
    const jobType = targetKindToJobType(s.target_kind);
    if (input.typeFilter !== "all" && jobType !== input.typeFilter) continue;
    const fromMs = Math.max(input.fromMs, new Date(s.created_at).getTime() || 0);
    for (const atMs of missedSlotTimes(s, fires.get(s.id) ?? [], fromMs, input.nowMs, input.cache))
      out.push({ scheduleId: s.id, scheduleName: s.name, jobType, atMs });
  }
  return out;
};

/** Binary-search a sorted-ascending number array for any value within `tol` of `target`. */
function hasMatchWithin(sorted: number[], target: number, tol: number): boolean {
  if (sorted.length === 0) return false;
  let lo = 0;
  let hi = sorted.length - 1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    const v = sorted[mid];
    if (Math.abs(v - target) <= tol) return true;
    if (v < target) lo = mid + 1;
    else hi = mid - 1;
  }
  // Check neighbors that the loop may have just stepped past.
  const candidates = [sorted[lo], sorted[hi]].filter((v) => typeof v === "number");
  return candidates.some((v) => Math.abs(v - target) <= tol);
}
