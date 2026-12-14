import {
  ArrowCounterClockwiseIcon,
  CalendarDotsIcon,
  CheckCircleIcon,
  CircleDashedIcon,
  CircleNotchIcon,
  ClockCounterClockwiseIcon,
  CodeSimpleIcon,
  DatabaseIcon,
  FlowArrowIcon,
  PauseCircleIcon,
  PlayIcon,
  ProhibitIcon,
  PulseIcon,
  RadioButtonIcon,
  RobotIcon,
  UploadSimpleIcon,
  XCircleIcon
} from "@phosphor-icons/react";
import type React from "react";

/**
 * Shared vocabulary for the coordinator dashboard. Job *type* and run
 * *status* are filters, never tabs — every surface composes from these
 * configs so a status dot looks identical on the Overview timeline, the
 * Runs table, and a run-detail header.
 */

// ── Run status ──────────────────────────────────────────────────────────────

export type RunStatus =
  | "running"
  | "suspended"
  | "done"
  | "failed"
  | "cancelled"
  | "queued"
  | "skipped"
  | "missing";

interface StatusMeta {
  label: string;
  /** Foreground text/icon color token. */
  fg: string;
  /** Soft background token for solid badges and timeline bars. */
  bg: string;
  icon: React.ElementType;
  spin?: boolean;
}

export const RUN_STATUS: Record<RunStatus, StatusMeta> = {
  running: {
    label: "Running",
    fg: "text-status-info",
    bg: "bg-status-info-series",
    icon: CircleNotchIcon,
    spin: true
  },
  suspended: {
    label: "Suspended",
    fg: "text-status-warning",
    bg: "bg-status-warning-series",
    icon: PauseCircleIcon
  },
  done: {
    label: "Succeeded",
    fg: "text-status-success",
    bg: "bg-status-success-series",
    icon: CheckCircleIcon
  },
  failed: {
    label: "Failed",
    fg: "text-status-error",
    bg: "bg-status-error-series",
    icon: XCircleIcon
  },
  cancelled: {
    label: "Cancelled",
    fg: "text-status-neutral",
    bg: "bg-status-neutral-series",
    icon: ProhibitIcon
  },
  queued: {
    label: "Queued",
    fg: "text-status-neutral",
    bg: "bg-status-neutral-series",
    icon: RadioButtonIcon
  },
  skipped: {
    label: "Skipped",
    fg: "text-status-neutral",
    bg: "bg-status-neutral-series",
    icon: CircleDashedIcon
  },
  missing: {
    label: "Missing",
    fg: "text-status-warning",
    bg: "bg-status-warning-series",
    icon: CircleDashedIcon
  }
};

/** Normalize any backend status string into a known RunStatus. */
export const normalizeStatus = (raw: string | null | undefined): RunStatus => {
  switch (raw) {
    case "running":
    case "delegating":
      return "running";
    case "suspended":
    case "awaiting_input":
      return "suspended";
    case "done":
      return "done";
    case "failed":
    case "timed_out":
      return "failed";
    case "cancelled":
      return "cancelled";
    case "queued":
      return "queued";
    case "skipped":
      return "skipped";
    case "missing":
      return "missing";
    default:
      return "running";
  }
};

// ── Job type ────────────────────────────────────────────────────────────────

export type JobType = "agent" | "dag" | "elt" | "monitor" | "function";

interface JobTypeMeta {
  label: string;
  /** Short label for dense surfaces. */
  short: string;
  fg: string;
  bg: string;
  /** Soft tinted background for badges. */
  tint: string;
  icon: React.ElementType;
  /** The debugging unit, surfaced in empty states and detail headers. */
  unit: string;
}

export const JOB_TYPE: Record<JobType, JobTypeMeta> = {
  agent: {
    label: "LLM Agent",
    short: "Agent",
    fg: "text-chart-cat-1",
    bg: "bg-chart-cat-1",
    tint: "bg-chart-cat-1/10 text-foreground",
    icon: RobotIcon,
    unit: "trace"
  },
  dag: {
    label: "DAG Automation",
    short: "DAG",
    fg: "text-chart-cat-2",
    bg: "bg-chart-cat-2",
    tint: "bg-chart-cat-2/10 text-foreground",
    icon: FlowArrowIcon,
    unit: "task graph"
  },
  elt: {
    label: "ELT Pipeline",
    short: "ELT",
    fg: "text-chart-cat-3",
    bg: "bg-chart-cat-3",
    tint: "bg-chart-cat-3/10 text-foreground",
    icon: DatabaseIcon,
    unit: "rows + freshness"
  },
  monitor: {
    label: "Monitor scan",
    short: "Monitor",
    fg: "text-chart-cat-4",
    bg: "bg-chart-cat-4",
    tint: "bg-chart-cat-4/10 text-foreground",
    icon: PulseIcon,
    unit: "anomaly scan"
  },
  function: {
    label: "Function Job",
    short: "Function",
    fg: "text-chart-cat-6",
    bg: "bg-chart-cat-6",
    tint: "bg-chart-cat-6/10 text-foreground",
    icon: CodeSimpleIcon,
    unit: "run log"
  }
};

export const JOB_TYPES: JobType[] = ["agent", "dag", "elt", "monitor", "function"];

/** Map a schedule `target_kind` to a job type. A health check files with the
 *  monitor scans, as its runs do (`sourceTypeToJobType`). */
export const targetKindToJobType = (kind: string): JobType => {
  if (kind === "airway") return "elt";
  if (kind === "agent") return "agent";
  if (kind === "monitor_scan" || kind === "health_eval") return "monitor";
  if (kind === "function") return "function";
  return "dag";
};

/** Map a run `source_type` to a job type. */
export const sourceTypeToJobType = (source: string | null | undefined): JobType => {
  switch (source) {
    case "workflow":
      return "dag";
    case "airway":
    // The queued drive of a chunked backfill; its chunks are `airway` runs.
    case "airway_backfill_range":
      return "elt";
    case "monitor_scan":
    // Insights delivery: the Slack post a scan queues when `.monitor.yml` has
    // a `notify:` block. Part of monitoring, not an agent run.
    case "anomaly_notify":
    // A workspace health check: it evaluates the `health_check:` block, no
    // model involved, so it is monitoring rather than an LLM agent run.
    case "health_eval_workspace":
      return "monitor";
    case "app_function":
      return "function";
    default:
      return "agent";
  }
};

// ── System internals ────────────────────────────────────────────────────────
//
// Background daemons that produce runs but aren't user-scheduled jobs:
// e.g. the preagg refresh worker, which fires a fresh rollup cycle every
// heartbeat. They aren't agent / DAG / ELT — the job-type badge
// misclassifies them. The UI replaces the JobTypeBadge with a SystemBadge
// for these so operators don't mistake heartbeat noise for their work.

/** Run source_types that are internal daemons, not user-scheduled jobs.
 *  `app_events_relay` moves an org's published custom-app events onto the
 *  queue: platform plumbing, filed in one of the org's app workspaces. Must
 *  match the backend's `SYSTEM_SOURCE_TYPES` (agentic runtime
 *  `lifecycle/crud/system_sources.rs`). */
const SYSTEM_SOURCE_TYPES: readonly string[] = [
  "preagg_cycle",
  "preview_analyze",
  "preview_schema_drop",
  "preview_compare",
  "preview_airway_sample",
  "custom_app_staging_migrations",
  "custom_app_sandbox_migrations",
  "custom_app_sandbox_oltp",
  "custom_app_env_oltp_branch",
  "custom_app_sandbox_teardown",
  "custom_app_usage_backfill",
  "custom_app_usage_purge",
  "custom_app_replay_forget",
  "app_events_relay",
  "app_table_watch",
  "oltp_changes_relay",
  "custom_app_build_checks",
  "custom_app_production_check_failed",
  "custom_app_build_checks_ai",
  "react_memory_merge"
];

export const isSystemSource = (source: string | null | undefined): boolean =>
  !!source && SYSTEM_SOURCE_TYPES.includes(source);

/** Schedule `target_kind`s the platform manages rather than a person: the row
 *  exists so the CADENCE is configurable, but the work behind it refreshes to
 *  the present — a monitor scan reads the warehouse as it is now; a health
 *  evaluation and a pre-aggregation cycle bring a cache up to date.
 *
 *  Two things follow, and both are why this list is shared rather than
 *  re-spelled at each site: the job-type badge would misclassify them (they are
 *  not agent / DAG / ELT), and there is no per-occurrence run to replay, so the
 *  server rejects a backfill for them and the UI must not offer one. */
const SYSTEM_MANAGED_TARGET_KINDS: readonly string[] = [
  "monitor_scan",
  "health_eval",
  "preagg_cycle"
];

/** A schedule whose runs are system daemon runs (`preagg_cycle`). The Runs page hides those
 *  runs unless its System filter is on, so the Jobs page hides the schedule the same way, and
 *  the Overview, which never fetches system runs, leaves it out of its counts. */
export const isSystemDaemonSchedule = (schedule: { target_kind?: string }): boolean =>
  isSystemSource(schedule.target_kind);

/** Whether a schedule is a system-managed job rather than user-created. */
export const isSystemSchedule = (schedule: { target_kind?: string; name?: string }): boolean =>
  !!schedule.target_kind && SYSTEM_MANAGED_TARGET_KINDS.includes(schedule.target_kind);

// ── Trigger source ──────────────────────────────────────────────────────────

export type Trigger = "scheduled" | "manual" | "backfill" | "retry" | "promote";

interface TriggerMeta {
  label: string;
  fg: string;
  tint: string;
  icon: React.ElementType;
}

export const TRIGGER: Record<Trigger, TriggerMeta> = {
  scheduled: {
    label: "Scheduled",
    fg: "text-muted-foreground",
    tint: "bg-muted text-foreground",
    icon: CalendarDotsIcon
  },
  manual: {
    label: "Manual",
    fg: "text-foreground",
    tint: "bg-muted text-foreground",
    icon: PlayIcon
  },
  backfill: {
    label: "Backfill",
    fg: "text-status-warning",
    tint: "bg-status-warning-bg text-status-warning",
    icon: ClockCounterClockwiseIcon
  },
  retry: {
    label: "Retry",
    fg: "text-foreground",
    tint: "bg-muted text-foreground",
    icon: ArrowCounterClockwiseIcon
  },
  // A promoted compile seeded this itself, because what it promoted changed
  // the definition the job builds from. Neither "Scheduled" (the cadence did
  // not fire) nor "Manual" (nobody clicked) — and reading as neither, which
  // an unrecognized trigger does, is what left a pending build invisible.
  promote: {
    label: "Promote",
    fg: "text-foreground",
    tint: "bg-muted text-foreground",
    icon: UploadSimpleIcon
  }
};

/** Normalize a backend trigger string into the typed union (or null). */
export const normalizeTrigger = (raw: string | null | undefined): Trigger | null => {
  switch (raw) {
    case "scheduled":
    case "manual":
    case "backfill":
    case "retry":
    case "promote":
      return raw;
    default:
      return null;
  }
};

// ── Time range ──────────────────────────────────────────────────────────────

export type TimeRange = "1h" | "24h" | "7d";

export const TIME_RANGES: { value: TimeRange; label: string; ms: number }[] = [
  { value: "1h", label: "1h", ms: 60 * 60 * 1000 },
  { value: "24h", label: "24h", ms: 24 * 60 * 60 * 1000 },
  { value: "7d", label: "7d", ms: 7 * 24 * 60 * 60 * 1000 }
];

export const rangeMs = (r: TimeRange): number =>
  TIME_RANGES.find((t) => t.value === r)?.ms ?? TIME_RANGES[1].ms;
