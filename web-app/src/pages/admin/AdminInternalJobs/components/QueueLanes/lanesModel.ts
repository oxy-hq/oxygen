import type { Lane, SetLaneLimitBody } from "@/services/api/internalJobs";
import { countOf } from "../../../utils";

/**
 * Queue lanes as pure functions: how a lane reads, the one sentence a limit change is
 * confirmed with, and the limit form's parsing, validation and request. (`zod` is not a
 * web-app dependency, so the form validates with these, through React Hook Form's own
 * `validate`.)
 */

/** "closed": limit 0. "full": at or over the limit with runs waiting. "unlimited": no limit at all. */
export type LaneState = "open" | "full" | "closed" | "unlimited";

type Limits = Pick<Lane, "max_in_flight" | "max_in_flight_per_workspace">;

export function laneState(
  lane: Pick<Lane, "in_flight" | "waiting" | "max_in_flight" | "max_in_flight_per_workspace">
): LaneState {
  if (lane.max_in_flight === 0) return "closed";
  if (lane.max_in_flight === null) {
    return lane.max_in_flight_per_workspace === null ? "unlimited" : "open";
  }
  return lane.in_flight >= lane.max_in_flight && lane.waiting > 0 ? "full" : "open";
}

/** "3" with no fleet-wide limit, "3 / 12" with one. */
export function inFlightLabel(lane: Pick<Lane, "in_flight" | "max_in_flight">): string {
  return lane.max_in_flight === null
    ? String(lane.in_flight)
    : `${lane.in_flight} / ${lane.max_in_flight}`;
}

/** The kinds a lane holds, or "everything else" for the default lane. */
export function kindsLabel(lane: Pick<Lane, "lane" | "kinds">): string {
  if (lane.lane === "default" && lane.kinds.length === 0) return "everything else";
  return lane.kinds.join(", ");
}

/** The per-workspace limit, or a dash. */
export function perWorkspaceLabel(lane: Pick<Lane, "max_in_flight_per_workspace">): string {
  return lane.max_in_flight_per_workspace === null ? "—" : String(lane.max_in_flight_per_workspace);
}

/** True when the lane has any limit set. */
export function hasLimit(lane: Limits): boolean {
  return lane.max_in_flight !== null || lane.max_in_flight_per_workspace !== null;
}

/** The confirm sentence: what the lane allows after the change, and what happens to the queue. */
export function limitConsequence(lane: Pick<Lane, "lane" | "waiting">, next: Limits): string {
  const { max_in_flight: all, max_in_flight_per_workspace: perWs } = next;
  const waiting = lane.waiting;
  if (all === null && perWs === null) {
    return waiting === 0
      ? `No limit on ${lane.lane}.`
      : `No limit on ${lane.lane}. ${countOf(waiting, "waiting run")} can start.`;
  }
  if (all === 0) {
    const held = waiting === 0 ? "" : ` ${countOf(waiting, "waiting run")} stay queued.`;
    return `${lane.lane} is closed: no run starts until this changes. Runs already going finish.${held}`;
  }
  const runs = (n: number) => countOf(n, `${lane.lane} run`);
  let allowed: string;
  if (all !== null && perWs !== null) {
    allowed = `At most ${runs(all)} in flight, ${perWs} per workspace.`;
  } else if (all !== null) {
    allowed = `At most ${runs(all)} in flight.`;
  } else {
    allowed = `At most ${runs(perWs as number)} in flight per workspace.`;
  }
  if (waiting === 0) return allowed;
  const stay = waiting === 1 ? "stays" : "stay";
  return `${allowed} ${countOf(waiting, "waiting run")} ${stay} queued until a place frees.`;
}

const MAX_LIMIT = 100_000;

/** A number field: empty is no limit (null), digits are a number, anything else is "invalid". */
export function parseLimitInput(text: string): number | null | "invalid" {
  const t = text.trim();
  if (t === "") return null;
  if (!/^\d+$/.test(t)) return "invalid";
  const n = Number(t);
  return Number.isSafeInteger(n) ? n : "invalid";
}

export interface LaneFormValues {
  maxInFlight: string;
  perWorkspace: string;
  reason: string;
}

export type LaneFormField = keyof LaneFormValues;

/** The form's field errors; an empty object is a valid form. */
export function validateLaneForm(v: LaneFormValues): Partial<Record<LaneFormField, string>> {
  const errors: Partial<Record<LaneFormField, string>> = {};
  const all = parseLimitInput(v.maxInFlight);
  const perWs = parseLimitInput(v.perWorkspace);
  if (all === "invalid" || (all !== null && all > MAX_LIMIT)) {
    errors.maxInFlight = `Enter a whole number from 0 to ${MAX_LIMIT.toLocaleString("en-US")}, or leave it empty.`;
  }
  if (perWs === "invalid" || (perWs !== null && (perWs < 1 || perWs > MAX_LIMIT))) {
    errors.perWorkspace = `Enter a whole number from 1 to ${MAX_LIMIT.toLocaleString("en-US")}, or leave it empty.`;
  }
  const reason = v.reason.trim();
  if (reason.length < 3) errors.reason = "Give a reason of at least 3 characters.";
  else if (reason.length > 500) errors.reason = "Keep the reason under 500 characters.";
  return errors;
}

/** The form's starting values: the lane's current limits, and no reason. */
export function laneFormDefaults(lane: Limits): LaneFormValues {
  return {
    maxInFlight: lane.max_in_flight === null ? "" : String(lane.max_in_flight),
    perWorkspace:
      lane.max_in_flight_per_workspace === null ? "" : String(lane.max_in_flight_per_workspace),
    reason: ""
  };
}

/** The two limits a valid form asks for. */
export function nextLimits(v: LaneFormValues): Limits {
  const all = parseLimitInput(v.maxInFlight);
  const perWs = parseLimitInput(v.perWorkspace);
  return {
    max_in_flight: all === "invalid" ? null : all,
    max_in_flight_per_workspace: perWs === "invalid" ? null : perWs
  };
}

/** The request for a valid form. */
export function toLaneBody(v: LaneFormValues): SetLaneLimitBody {
  return { ...nextLimits(v), reason: v.reason.trim() };
}
