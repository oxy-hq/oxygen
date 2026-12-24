/** A tenant's maintenance control, as `GET|PUT .../airhouse/maintenance` answers it. */
export interface TenantMaintenance {
  tenant: string;
  paused: boolean;
  reason: string | null;
  paused_by: string | null;
  paused_at: string | null;
  /** `null` for a pause that lasts until someone resumes it. */
  paused_until: string | null;
  /** A run request no maintenance cycle has picked up yet. */
  run_requested_at: string | null;
}

/** The body of the `PUT`. Who paused it is the server's to say. */
export type MaintenanceChange =
  { paused: true; reason: string; paused_until?: string } | { paused: false };

export const MAX_REASON_CHARS = 500;

export const NO_ROUTE_COPY = "Not available on this Airhouse build.";
export const PAUSE_COPY = "A pause does not stop work already running.";
export const RUN_COPY = "Run first starts nothing now. The next cycle takes this tenant first.";

/** `2026-12-23 18:00 UTC`, or the text as sent when it is not a time. */
export function formatTime(iso: string): string {
  const date = new Date(iso);
  if (Number.isNaN(date.getTime())) return iso;
  return `${date.toISOString().slice(0, 16).replace("T", " ")} UTC`;
}

export interface PauseDraft {
  reason: string;
  /** A `datetime-local` value, in the reader's own time; empty for no end. */
  until: string;
}

export interface ParsedPause {
  /** What to send, or `null` while the form is wrong or unfinished. */
  change: MaintenanceChange | null;
  untilError: string | null;
}

export function parsePause({ reason, until }: PauseDraft, now: number): ParsedPause {
  const trimmed = reason.trim();
  const end = until === "" ? null : new Date(until);
  const untilError = end !== null && !(end.getTime() > now) ? "Pick a time in the future." : null;
  if (trimmed === "" || Array.from(trimmed).length > MAX_REASON_CHARS || untilError !== null) {
    return { change: null, untilError };
  }
  const change: MaintenanceChange = { paused: true, reason: trimmed };
  if (end !== null) change.paused_until = end.toISOString();
  return { change, untilError };
}

/** What a failed read was, from the server's status. */
export type MaintenanceFailure = "no-route" | "other";

export function failureOf(status: number | undefined): MaintenanceFailure {
  return status === 501 ? "no-route" : "other";
}
