import type {
  AppPauseBody,
  FunctionPause,
  FunctionPauseBody,
  FunctionsAccess,
  PauseScope
} from "@/types/appPauses";

/**
 * The pure half of pausing: how long a pause lasts, the request each choice sends, what a
 * pause that is already on says about itself, and the sentence that names the consequence
 * before anyone confirms. Nothing here reads a clock it was not handed.
 */

/** The server's cap on a function pause's reason. */
export const REASON_MAX = 500;

export const DURATIONS = [
  { id: "until-resumed", label: "Until resumed", words: null, ms: null },
  { id: "1h", label: "1 hour", words: "1 hour", ms: 3_600_000 },
  { id: "4h", label: "4 hours", words: "4 hours", ms: 4 * 3_600_000 },
  { id: "24h", label: "24 hours", words: "24 hours", ms: 24 * 3_600_000 }
] as const;
export type DurationId = (typeof DURATIONS)[number]["id"];

/** What the dialog collects. */
export interface PauseChoice {
  reason: string;
  duration: DurationId;
  scope: PauseScope;
  /** On a resume of the app's pause: drop the queued runs it held. */
  discard?: boolean;
}

/** `until` for a duration chosen at `now`: an RFC 3339 instant, or null for "until resumed". */
export function untilFor(duration: DurationId, now: number): string | null {
  const ms = DURATIONS.find((d) => d.id === duration)?.ms ?? null;
  return ms === null ? null : new Date(now + ms).toISOString();
}

/** Why the reason cannot be sent, or null. A function pause needs one; the app's may omit it. */
export function reasonProblem(reason: string, required: boolean): string | null {
  const trimmed = reason.trim();
  if (required && trimmed === "") return "A reason is required.";
  if (trimmed.length > REASON_MAX) return `At most ${REASON_MAX} characters.`;
  return null;
}

/** The body that pauses the whole app. `reason` and `until` are left out when not given,
 *  so the documented `{ paused: true }` still works. */
export function appPauseBody(choice: PauseChoice, now: number): AppPauseBody {
  const reason = choice.reason.trim();
  const until = untilFor(choice.duration, now);
  return { paused: true, ...(reason ? { reason } : {}), ...(until ? { until } : {}) };
}

/** The body that resumes the whole app; with `discard`, the queued runs the pause held are
 *  dropped instead of started (`discardQueued`). */
export const appResumeBody = (discard = false): AppPauseBody =>
  discard ? { paused: false, discardQueued: true } : { paused: false };

/** The body that pauses one function (`scope: "all"`) or only its schedule. */
export function functionPauseBody(choice: PauseChoice, now: number): FunctionPauseBody {
  const until = untilFor(choice.duration, now);
  return {
    paused: true,
    scope: choice.scope,
    reason: choice.reason.trim(),
    ...(until ? { until } : {})
  };
}

/** The body that resumes one function or its schedule. */
export const functionResumeBody = (): FunctionPauseBody => ({ paused: false });

/** A pause still holds unless its `until` has passed. The server drops an expired one, but a
 *  page left open can hold one that has lapsed since it was read. */
export function holds(pause: Pick<FunctionPause, "until">, now: number): boolean {
  if (pause.until === null) return true;
  const until = Date.parse(pause.until);
  return Number.isNaN(until) || until > now;
}

/** How long a timed pause has left: "until resumed" for none, else "42m left", "3h 20m left",
 *  "2d left". An instant that has passed reads "ended". */
export function remaining(until: string | null, now: number): string {
  if (until === null) return "until resumed";
  const ms = Date.parse(until) - now;
  if (Number.isNaN(ms)) return "until resumed";
  if (ms <= 0) return "ended";
  const minutes = Math.ceil(ms / 60_000);
  if (minutes < 60) return `${minutes}m left`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) {
    const rest = minutes % 60;
    return rest === 0 ? `${hours}h left` : `${hours}h ${rest}m left`;
  }
  return `${Math.floor(hours / 24)}d left`;
}

/** The functions of `access` that are paused and still hold, by name. */
export function heldFunctions(
  access: FunctionsAccess | undefined,
  now: number
): [string, FunctionPause][] {
  if (!access) return [];
  return Object.entries(access.functions)
    .filter(([, pause]) => holds(pause, now))
    .sort(([a], [b]) => a.localeCompare(b));
}

/** What a pause is aimed at: the whole app, one function, or only a function's schedule. */
export type PauseTarget =
  { kind: "app"; appName: string } | { kind: "function"; name: string; scope: PauseScope };

export interface PauseCopy {
  title: string;
  /** One sentence naming what changes, said before the confirm. */
  consequence: string;
  confirm: string;
}

const wordsFor = (duration: DurationId): string | null =>
  DURATIONS.find((d) => d.id === duration)?.words ?? null;

/** The title, the consequence and the verb of a pause (`pausing`) or a resume. */
export function pauseCopy(target: PauseTarget, pausing: boolean, duration: DurationId): PauseCopy {
  const words = wordsFor(duration);
  const how = words ? `for ${words}, then run again` : "until resumed";
  if (target.kind === "app") {
    const app = target.appName;
    return pausing
      ? {
          title: `Pause ${app}'s functions?`,
          consequence: `Every function of ${app} will be refused in every environment ${how}. Its queued runs wait. Webhook senders get a 503 and retry.`,
          confirm: "Pause functions"
        }
      : {
          title: `Resume ${app}'s functions?`,
          consequence: `Every function of ${app} runs again and its schedules fire. The runs that queued while it was paused start, unless you discard them. A function paused on its own stays paused.`,
          confirm: "Resume functions"
        };
  }
  const { name } = target;
  if (target.scope === "schedule") {
    return pausing
      ? {
          title: `Pause ${name}'s schedule?`,
          consequence: `${name}'s schedule stops firing in every environment ${words ? `for ${words}` : "until resumed"}. A person or a webhook can still run it.`,
          confirm: "Pause schedule"
        }
      : {
          title: `Resume ${name}'s schedule?`,
          consequence: `${name}'s schedule fires again at its next time.`,
          confirm: "Resume schedule"
        };
  }
  return pausing
    ? {
        title: `Pause ${name}?`,
        consequence: `${name} will be refused in every environment ${how}, however it starts: a call, a schedule, a webhook or Run now. Webhook senders get a 503 and retry.`,
        confirm: "Pause function"
      }
    : {
        title: `Resume ${name}?`,
        consequence: `${name} runs again, however it starts: a call, a schedule, a webhook or Run now.`,
        confirm: "Resume function"
      };
}
