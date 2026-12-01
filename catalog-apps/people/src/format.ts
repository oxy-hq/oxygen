import type { StatusTone } from "@oxy-hq/sdk/ui";
import type { Job, Status } from "./api";

export const STATUS_LABEL: Record<Status, string> = {
  active: "Active",
  starting: "Starting",
  leaving: "Leaving",
  former: "Former",
  no_record: "No record"
};

/** What each status means at a glance: a person leaving wants a look, one starting is news. */
export const STATUS_TONE: Record<Status, StatusTone> = {
  active: "success",
  starting: "info",
  leaving: "warning",
  former: "neutral",
  no_record: "neutral"
};

const DAY = new Intl.DateTimeFormat("en-US", {
  month: "short",
  day: "numeric",
  year: "numeric",
  timeZone: "UTC"
});

/** "2025-03-04" -> "Mar 4, 2025". A date the function sends is a calendar day, not an instant. */
export function day(iso: string | null | undefined): string {
  if (!iso) return "—";
  const d = new Date(`${iso.slice(0, 10)}T00:00:00Z`);
  return Number.isNaN(d.getTime()) ? iso : DAY.format(d);
}

/** "Shift lead · Brentwood", one job to a string. */
export function jobText(job: Job): string {
  return job.location ? `${job.position} · ${job.location}` : job.position;
}

/** "Ada Lovelace" -> "AL", "cher" -> "C". */
export function initials(name: string): string {
  const words = name.trim().split(/\s+/).filter(Boolean);
  const first = words[0]?.[0] ?? "?";
  const last = words.length > 1 ? (words[words.length - 1]?.[0] ?? "") : "";
  return (first + last).toUpperCase();
}

/** "Brentwood, Davis and Encinitas". */
export function list(names: readonly string[]): string {
  if (names.length <= 1) return names[0] ?? "";
  return `${names.slice(0, -1).join(", ")} and ${names[names.length - 1]}`;
}

/** Today as a calendar day, in the viewer's own zone. */
export function today(): string {
  const now = new Date();
  const local = new Date(now.getTime() - now.getTimezoneOffset() * 60_000);
  return local.toISOString().slice(0, 10);
}
