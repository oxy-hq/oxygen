/**
 * A tenant's diagnosis logs, as the console reads and switches them: structured engine
 * logs for a bounded time, on every pod that holds an instance of the tenant.
 *
 * Pure: no React, no clock. The server asks every pod and answers one `state` for the
 * whole and one `outcome` per pod; this file is the words for each, so an engine that
 * cannot do this, a tenant that is idle, a pod with no token and a pod that is down each
 * read as what they are. The bounds are the engine's (1 to 30 minutes, 5 by default).
 */
import { readAt } from "../AdminAirhouseStats/format";

export type PodOutcome =
  | "on"
  | "off"
  | "idle"
  | "unsupported"
  | "forbidden"
  | "rejected"
  | "unavailable"
  | "unreachable"
  | "failed";

export type DiagnosisState = PodOutcome | "no_pods";

export interface PodDiagnosis {
  pod: string;
  pod_address: string;
  outcome: PodOutcome;
  types?: string[];
  until?: string;
  remaining_seconds?: number;
  entries_emitted?: number;
  entries_dropped?: number;
  /** The pod's own words, for an answer there is no sentence for. */
  message?: string;
}

/** What `GET`, `POST` and `DELETE /admin/workspaces/{id}/airhouse/diagnostics` answer. */
export interface Diagnosis {
  tenant: string;
  state: DiagnosisState;
  /** When the switch turns itself off: the latest of the pods that have it on. */
  until?: string;
  remaining_seconds?: number;
  default_minutes: number;
  max_minutes: number;
  /** Where the engine writes the entries. */
  log_target: string;
  pods: PodDiagnosis[];
  pool_errors?: string[];
}

export const DEFAULT_MINUTES = 5;
export const MAX_MINUTES = 30;

/** The one line that says where the logs go. */
export const whereLogsGo = (target: string): string =>
  `The engine writes them to its own log, target ${target}. Read them in the log pipeline, not here.`;

export interface StateCopy {
  /** What the panel says. */
  text: string;
  /** `ok` is a working state, `quiet` needs nothing, `problem` is one an operator can act on. */
  tone: "ok" | "quiet" | "problem";
}

/** The words for each state. An engine that cannot do this is a sentence, not an error. */
export function stateCopy(state: DiagnosisState): StateCopy {
  switch (state) {
    case "on":
      return { text: "On", tone: "ok" };
    case "off":
      return { text: "Off", tone: "quiet" };
    case "idle":
      return {
        text: "The tenant is idle: no pod holds an instance of it. Run a query first, then turn it on.",
        tone: "quiet"
      };
    case "unsupported":
      return { text: "This engine version cannot do this.", tone: "quiet" };
    case "forbidden":
      return {
        text: "Switching is off on this Airhouse: its pods have no monitoring token. Set AIRHOUSE_MONITORING_TOKEN on them and on Oxy.",
        tone: "problem"
      };
    case "rejected":
      return {
        text: "Airhouse rejected Oxy's monitoring token. AIRHOUSE_MONITORING_TOKEN must be the same value on Oxy and on the pods.",
        tone: "problem"
      };
    case "unavailable":
      return { text: "A pod answered that it cannot do this now (503).", tone: "problem" };
    case "unreachable":
      return { text: "No pod answered.", tone: "problem" };
    case "failed":
      return { text: "A pod refused. Its words are below.", tone: "problem" };
    case "no_pods":
      return {
        text: "Oxy does not know where Airhouse's pods are, so it cannot ask them.",
        tone: "quiet"
      };
  }
}

/** The words after "until": `09:15:00 UTC`, and about how long is left. */
export function untilText(d: Pick<Diagnosis, "until" | "remaining_seconds">): string | null {
  if (d.until === undefined && d.remaining_seconds === undefined) return null;
  const at = d.until === undefined ? null : `until ${readAt(d.until)}`;
  const left = d.remaining_seconds === undefined ? null : timeLeft(d.remaining_seconds);
  return [at, left].filter((x) => x !== null).join(", ");
}

/** `3 min left`, `45 s left`: the unit a person acts on. */
export function timeLeft(seconds: number): string {
  if (seconds < 60) return `${Math.max(Math.floor(seconds), 0)} s left`;
  return `${Math.ceil(seconds / 60)} min left`;
}

export type MinutesResult = { ok: true; minutes: number } | { ok: false; error: string };

/** The minutes field: whole, 1 to the engine's most. Empty is the default. */
export function parseMinutes(text: string, max: number = MAX_MINUTES): MinutesResult {
  const t = text.trim();
  if (t === "") return { ok: true, minutes: DEFAULT_MINUTES };
  if (!/^\d+$/.test(t)) return { ok: false, error: "Whole minutes only." };
  const minutes = Number(t);
  if (minutes < 1 || minutes > max) return { ok: false, error: `From 1 to ${max} minutes.` };
  return { ok: true, minutes };
}

/** The pods that took part, as a line: `dp-0 on, dp-1 idle`. */
export const podLine = (pods: PodDiagnosis[]): string =>
  pods.map((p) => `${p.pod} ${p.outcome.replace("_", " ")}`).join(", ");

/** What a failed request was, from the server's status: Oxy's own preconditions. */
export type DiagnosisFailure = "no-tenant" | "removing" | "not-configured" | "invalid" | "other";

export function failureOf(status: number | undefined): DiagnosisFailure {
  switch (status) {
    case 404:
      return "no-tenant";
    case 409:
      return "removing";
    case 503:
      return "not-configured";
    case 400:
      return "invalid";
    default:
      return "other";
  }
}

/** What turning the logs off answered: a success line, or the state's own sentence. */
export type OffNotice = { ok: true } | { ok: false; text: string };

export const offNotice = (state: DiagnosisState): OffNotice =>
  state === "off" || state === "idle" ? { ok: true } : { ok: false, text: stateCopy(state).text };
