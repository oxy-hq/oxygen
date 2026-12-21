import { isAxiosError } from "axios";
import type { CreatePauseBody, PauseScope, QueuePause } from "@/services/api/internalJobs";
import { formatDurationMs } from "../JobsConsole/tasksModel";

/**
 * Queue pauses as pure functions: how a pause reads, when it lifts, and the pause form's
 * validation and request. (`zod` is not a web-app dependency, so the form validates with
 * these, through React Hook Form's own `validate`.)
 */

/**
 * What a pause holds, as a short phrase: "Everything", "Kind: airway", "Workspace: Acme",
 * "App: Kept · production".
 */
export function pauseTitle(p: Pick<QueuePause, "scope" | "target" | "target_label">): string {
  switch (p.scope) {
    case "all":
      return "Everything";
    case "source_type":
      return `Kind: ${p.target}`;
    case "workspace":
      return `Workspace: ${p.target_label ?? p.target}`;
    case "app": {
      const slash = p.target.indexOf("/");
      const app = slash < 0 ? p.target : p.target.slice(0, slash);
      const environment = slash < 0 ? "" : p.target.slice(slash + 1);
      return `App: ${p.target_label ?? app}${environment ? ` · ${environment}` : ""}`;
    }
  }
}

/** When a pause lifts: "lifts in 42 min", or "until resumed" when it has no end. */
export function liftsIn(expiresAt: string | null, now: number = Date.now()): string {
  if (expiresAt === null) return "until resumed";
  const ms = Date.parse(expiresAt) - now;
  if (!Number.isFinite(ms) || ms <= 0) return "lifting now";
  if (ms < 60_000) return "lifts in under a minute";
  return `lifts in ${formatDurationMs(Math.ceil(ms / 60_000) * 60_000)}`;
}

/** The runs waiting behind a pause. */
export function heldLabel(n: number): string {
  if (n === 0) return "no runs waiting";
  return n === 1 ? "1 run waiting" : `${n.toLocaleString("en-US")} runs waiting`;
}

/** The staff-only endpoint answers 404 to a bounded grant: the control is then absent. */
export function isPausesHidden(error: unknown): boolean {
  return isAxiosError(error) && error.response?.status === 404;
}

export type PauseDuration = "15m" | "1h" | "4h" | "until";

export const PAUSE_DURATIONS: readonly { id: PauseDuration; label: string; secs: number | null }[] =
  [
    { id: "15m", label: "15 minutes", secs: 900 },
    { id: "1h", label: "1 hour", secs: 3_600 },
    { id: "4h", label: "4 hours", secs: 14_400 },
    { id: "until", label: "Until resumed", secs: null }
  ];

export interface PauseFormValues {
  scope: PauseScope;
  target: string;
  reason: string;
  duration: PauseDuration;
}

export const PAUSE_DEFAULTS: PauseFormValues = {
  scope: "all",
  target: "",
  reason: "",
  duration: "1h"
};

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/** The form's field errors; an empty object is a valid form. */
export function validatePause(v: PauseFormValues): Partial<Record<"target" | "reason", string>> {
  const errors: Partial<Record<"target" | "reason", string>> = {};
  const target = v.target.trim();
  if (v.scope === "source_type" && target === "") errors.target = "Name the kind of work.";
  if (v.scope === "workspace") {
    if (target === "") errors.target = "Enter the workspace id.";
    else if (!UUID.test(target)) errors.target = "A workspace id is a UUID.";
  }
  if (v.reason.trim().length < 3) errors.reason = "Give a reason of at least 3 characters.";
  return errors;
}

/** The request for a valid form: no target for "all", the chosen duration in seconds. */
export function toPauseBody(v: PauseFormValues): CreatePauseBody {
  const secs = PAUSE_DURATIONS.find((d) => d.id === v.duration)?.secs ?? null;
  return {
    scope: v.scope,
    ...(v.scope === "all" ? {} : { target: v.target.trim() }),
    reason: v.reason.trim(),
    ...(secs === null ? {} : { expires_in_secs: secs })
  };
}

/** The consequence, stated once at the confirm. */
export function consequence(v: Pick<PauseFormValues, "scope" | "target">): string {
  const what =
    v.scope === "all"
      ? "everything"
      : v.scope === "workspace"
        ? `workspace ${v.target.trim()}`
        : v.target.trim();
  return `New runs of ${what} stop starting until this is lifted. Runs already in progress finish. Scheduled work still queues and starts when you resume.`;
}
