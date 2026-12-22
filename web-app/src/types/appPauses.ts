/**
 * The operator control plane's wire shapes: pauses, the schedule's health, who made an
 * invocation, and the fleet's failing functions. One file because they ship together
 * (`GET /customer-apps/{id}/functions-access`, the function list's `pause` and
 * `schedule_health`, the invocation rows' `caller`, `GET /customer-apps/function-failures/summary`).
 */

/** What a pause holds: every way the function can start, or only its cron fires. */
export type PauseScope = "all" | "schedule";

/** One pause that still holds. `until` is an RFC 3339 instant, or null for "until resumed". */
export interface FunctionPause {
  scope: PauseScope;
  reason: string;
  by: string;
  at: string;
  until: string | null;
}

/** `GET`/`PUT /customer-apps/{id}/functions-access[/{function}]`. */
export interface FunctionsAccess {
  /** The effective app-level state. */
  paused: boolean;
  /** The app-level pause's note, or null (also null for a pause set with no note). */
  pause: FunctionPause | null;
  /** Per-function pauses that still hold, by function name. */
  functions: Record<string, FunctionPause>;
}

/** `PUT /customer-apps/{id}/functions-access`. */
export interface AppPauseBody {
  paused: boolean;
  reason?: string;
  until?: string;
  /** With `paused: false`: drop the queued runs the pause held instead of starting them. */
  discardQueued?: boolean;
}

/** `PUT /customer-apps/{id}/functions-access/{function}`. */
export interface FunctionPauseBody {
  paused: boolean;
  scope?: PauseScope;
  reason?: string;
  until?: string;
}

/** The function list's reading of a schedule's recent fires; null for a function with none. */
export interface ScheduleHealth {
  last_at: string | null;
  last_status: string | null;
  /** From the newest fire back, while each was a failure by the pager's rule. */
  consecutive_failures: number;
  /** How many fires were read: at most 20. Equal to `consecutive_failures` means "at least". */
  checked: number;
}

/** Who made an invocation. `system` is a schedule, webhook, event or task with no person. */
export interface InvocationCaller {
  kind: "user" | "token" | "system";
  label: string | null;
}

/** One function that is failing in production, with the app it belongs to. */
export interface FunctionFailureGroup {
  org_id: string;
  /** Null only when the org's row could not be read: the row then has no link. */
  org_slug: string | null;
  org_name: string | null;
  app_id: string;
  app_slug: string;
  app_name: string;
  function_name: string;
  failures: number;
  first_failed_at: string;
  last_failed_at: string;
  kinds: string[];
  fingerprints: number;
  /** The newest failure's error text, cut to 500 characters. */
  sample_error: string | null;
  functions_paused: boolean;
  function_paused: boolean;
}

/** `GET /customer-apps/function-failures/summary`. */
export interface FunctionFailureSummary {
  since: string;
  until: string;
  groups: FunctionFailureGroup[];
  /** Every failure in the window and scope, not only the returned groups'. */
  total_failures: number;
  /** More groups existed than were returned (200). */
  truncated: boolean;
}

export interface FunctionFailureQuery {
  since: string;
  until: string;
  orgId?: string;
}
