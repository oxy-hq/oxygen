import type { WorkspaceHealthEntry, WorkspaceHealthStatus } from "@/services/api/workspaceHealth";
import type { AdminStatusTone } from "./AdminStatusPill";
import type { AdminTone } from "./adminTone";

/**
 * Maps a workspace health status to a semantic status-pill tone. Shared
 * by the cross-tenant rollup (`AdminWorkspaceHealth`) and the per-workspace
 * Health tab on the workspace detail page.
 *
 * Tones match the rest of the admin operator console (where `ok` already
 * renders green for e.g. a "Ready" workspace) — the customer-facing
 * "green = workflow-node success only" rule does not apply to this surface.
 *   unhealthy → danger  (destructive token)
 *   degraded  → warn    (warning token)
 *   healthy   → ok      (success token)
 */
export function workspaceHealthTone(status: WorkspaceHealthStatus): AdminStatusTone {
  switch (status) {
    case "unhealthy":
      return "danger";
    case "degraded":
      return "warn";
    case "healthy":
      return "ok";
  }
}

/**
 * How many of a workspace's own check intervals may pass before its verdict stops
 * counting as current. Three, so one slow pass or one busy queue is not an alert.
 */
export const STALE_AFTER_INTERVALS = 3;
/** `health_check.interval`'s default, for a row whose cadence is not known. */
const DEFAULT_INTERVAL_SECS = 3600;

/**
 * Why a verdict stopped moving, as far as the schedule can say.
 *
 * - `opted_out` — the schedule is switched off: health checks are opt-in (#2838) and the
 *   workspace's `config.yml` no longer carries a `health_check:` block.
 * - `unscheduled` — the workspace has no schedule row at all.
 * - `not_running` — it is scheduled and should have been checked; the evaluator is not
 *   getting to it. The one that means a platform problem.
 */
export type StaleWhy = "opted_out" | "unscheduled" | "not_running";

export type HealthFreshness =
  | { stale: false; checkedAt: string | null }
  | { stale: true; checkedAt: string | null; why: StaleWhy };

type FreshnessInput = Pick<
  WorkspaceHealthEntry,
  "checked_at" | "schedule_enabled" | "interval_secs"
>;

/**
 * Whether a stored verdict is still a statement about today.
 *
 * The rollup serves the last row the eval pass wrote, and nothing deletes one, so a
 * workspace that stopped being evaluated keeps its last word forever: on prod, ten
 * workspaces read "healthy" from verdicts written in July and August. A verdict older
 * than `STALE_AFTER_INTERVALS` of its own cadence is stale, whatever it says.
 */
export function healthFreshness(ws: FreshnessInput, now = Date.now()): HealthFreshness {
  const checkedAt = ws.checked_at;
  const intervalSecs = ws.interval_secs ?? DEFAULT_INTERVAL_SECS;
  const fresh =
    checkedAt !== null &&
    now - new Date(checkedAt).getTime() <= STALE_AFTER_INTERVALS * intervalSecs * 1000;
  if (fresh) return { stale: false, checkedAt };
  // `undefined` is a server too old to say, so it falls to `not_running`: only `null`
  // means "no row".
  const why: StaleWhy =
    ws.schedule_enabled === false
      ? "opted_out"
      : ws.schedule_enabled === null
        ? "unscheduled"
        : "not_running";
  return { stale: true, checkedAt, why };
}

export const STALE_WHY_LABEL: Record<StaleWhy, string> = {
  opted_out: "health checks are off in config.yml",
  unscheduled: "no health schedule",
  not_running: "scheduled, but not evaluated"
};

/** The same, short enough for a table column or a count ("9 with checks off …"). */
export const STALE_WHY_SHORT: Record<StaleWhy, string> = {
  opted_out: "checks off in config.yml",
  unscheduled: "no schedule",
  not_running: "scheduled, not evaluated"
};

/** "Aug 31", or "Aug 31, 2025" outside the current year; "never" with no date. */
export function shortDate(iso: string | null, now = Date.now()): string {
  if (!iso) return "never";
  const d = new Date(iso);
  const sameYear = d.getFullYear() === new Date(now).getFullYear();
  return d.toLocaleDateString("en-US", {
    month: "short",
    day: "numeric",
    ...(sameYear ? {} : { year: "numeric" })
  });
}

/** "not checked since Aug 31". */
export function notCheckedSince(f: HealthFreshness, now = Date.now()): string {
  return f.checkedAt ? `not checked since ${shortDate(f.checkedAt, now)}` : "never checked";
}

/**
 * The one answer to "what is this workspace's health, today?", read by every surface:
 * the rail badge, the page's KPIs, the by-workspace table, the cause cards and the
 * console home. Each used to re-derive it from `status` and `healthFreshness`, and three
 * review rounds in a row found one that had not learned the newest state. A new state
 * goes here, and `HEALTH_CLASS` says what each surface does with it.
 *
 * - `healthy` / `failing` — a current verdict, read at its word.
 * - `not_running` / `unscheduled` — stale where the platform owed a fresh one.
 * - `opted_out` — stale because the tenant switched checks off in `config.yml`. The
 *   product treats it as absent, not failing: listed, muted, never a finding, or the
 *   console would cry wolf about the tenant's own choice forever.
 */
export type HealthClass = "healthy" | "failing" | StaleWhy;

type ClassInput = FreshnessInput & Pick<WorkspaceHealthEntry, "status">;

export function classifyHealth(ws: ClassInput, now = Date.now()): HealthClass {
  const f = healthFreshness(ws, now);
  if (f.stale) return f.why;
  return ws.status === "healthy" ? "healthy" : "failing";
}

/**
 * What each class is on screen. `tone`/`label` `null` mean "the verdict's own": only a
 * current verdict is shown as what it says.
 */
export const HEALTH_CLASS: Record<
  HealthClass,
  { attention: boolean; tone: AdminTone | null; label: string | null }
> = {
  healthy: { attention: false, tone: null, label: null },
  failing: { attention: true, tone: null, label: null },
  not_running: { attention: true, tone: "warn", label: "stale" },
  unscheduled: { attention: true, tone: "warn", label: "stale" },
  opted_out: { attention: false, tone: "muted", label: "opted out" }
};

/** The pill a workspace's health is drawn as, on any surface. */
export function healthPill(ws: ClassInput, now = Date.now()): { tone: AdminTone; label: string } {
  const c = HEALTH_CLASS[classifyHealth(ws, now)];
  return { tone: c.tone ?? workspaceHealthTone(ws.status), label: c.label ?? ws.status };
}

/** Whether someone should look: a failing current verdict, or a stale one the platform owes. */
export function needsAttention(ws: ClassInput, now = Date.now()): boolean {
  return HEALTH_CLASS[classifyHealth(ws, now)].attention;
}

/** How many workspaces are in each class: the one count every KPI and summary reads. */
export function countByClass(
  workspaces: ClassInput[],
  now = Date.now()
): Record<HealthClass, number> {
  const counts: Record<HealthClass, number> = {
    healthy: 0,
    failing: 0,
    not_running: 0,
    unscheduled: 0,
    opted_out: 0
  };
  for (const ws of workspaces) counts[classifyHealth(ws, now)] += 1;
  return counts;
}

/** An outage happening now: a current verdict of `unhealthy`. A frozen one is history. */
export function isUnhealthyNow(ws: ClassInput, now = Date.now()): boolean {
  return classifyHealth(ws, now) === "failing" && ws.status === "unhealthy";
}
