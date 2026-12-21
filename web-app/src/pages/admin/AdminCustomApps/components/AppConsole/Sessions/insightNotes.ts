import { formatDate } from "@/libs/utils/date";
import type { InsightNote } from "@/services/api/appInsightsAi";
import { formatClock } from "./timeline";
import { WINDOWS } from "./windows";

/**
 * A model's note, read without trusting its shape. The server checks the shape before
 * storing (`insights_ai/prompts.rs`), but a body is JSON from a model all the same, so
 * every field is read as what it is or not at all.
 */

export type TimedNote = { at: string; atMs: number | null; note: string };
export type SessionNoteBody = { summary: string; notes: TimedNote[] };
export type DigestFinding = { title: string; detail: string; screen: string; sessions: string[] };
export type DigestBody = { headline: string; findings: DigestFinding[] };
export type AskBody = { answer: string; sessions: string[] };

const record = (v: unknown): Record<string, unknown> | null =>
  typeof v === "object" && v !== null && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
const text = (v: unknown): string => (typeof v === "string" ? v.trim() : "");
const list = (v: unknown): unknown[] => (Array.isArray(v) ? v : []);
const ids = (v: unknown): string[] => list(v).map(text).filter(Boolean);
/** A whole count or a time in ms: a finite number not below zero, or nothing. */
const count = (v: unknown): number | null =>
  typeof v === "number" && Number.isFinite(v) && v >= 0 ? Math.floor(v) : null;

/** `m:ss` or `h:mm:ss` as milliseconds, the clock the player and the model both use. */
export function parseClock(clock: string): number | null {
  const parts = clock.trim().split(":");
  if (parts.length < 2 || parts.length > 3 || parts.some((p) => !/^\d+$/.test(p))) return null;
  const [h, m, s] = parts.length === 3 ? parts.map(Number) : [0, ...parts.map(Number)];
  if (s > 59 || (parts.length === 3 && m > 59)) return null;
  return ((h * 60 + m) * 60 + s) * 1000;
}

export function sessionBodyOf(body: unknown): SessionNoteBody | null {
  const b = record(body);
  const summary = text(b?.summary);
  if (!summary) return null;
  const notes = list(b?.notes)
    .map((n) => {
      const r = record(n);
      const at = text(r?.at);
      return { at, atMs: parseClock(at), note: text(r?.note) };
    })
    .filter((n) => n.note);
  return { summary, notes };
}

export function digestBodyOf(body: unknown): DigestBody | null {
  const b = record(body);
  const headline = text(b?.headline);
  if (!headline) return null;
  const findings = list(b?.findings)
    .map((f) => {
      const r = record(f);
      return {
        title: text(r?.title),
        detail: text(r?.detail),
        screen: text(r?.screen),
        sessions: ids(r?.sessions)
      };
    })
    .filter((f) => f.title || f.detail);
  return { headline, findings };
}

export function askBodyOf(body: unknown): AskBody | null {
  const b = record(body);
  const answer = text(b?.answer);
  return answer ? { answer, sessions: ids(b?.sessions) } : null;
}

/** Why a note was not written: a failed or skipped note's own words. */
export function reasonOf(note: Pick<InsightNote, "status" | "body">): string | null {
  if (note.status === "done") return null;
  return (
    text(record(note.body)?.reason) ||
    (note.status === "skipped" ? "It was skipped." : "It could not be written.")
  );
}

/**
 * The note a request is waiting for: the newest one, once it is not the note the
 * subject already had when it was asked (`notBefore`, its `createdAt`). A digest or a
 * question has a fresh key, so any note under it is the answer.
 */
export function arrivedNote(
  notes: readonly InsightNote[] | undefined,
  notBefore: string | null
): InsightNote | null {
  const newest = notes?.[0];
  if (!newest) return null;
  return newest.createdAt === notBefore ? null : newest;
}

/** A window's length as a sentence names it: "24 hours", "7 days", "1 hour". */
export function hoursPhrase(hours: number): string {
  const picked = WINDOWS.find((w) => w.value === hours);
  if (picked) return picked.phrase;
  if (hours % 24 === 0) return hours === 24 ? "1 day" : `${hours / 24} days`;
  return hours === 1 ? "1 hour" : `${hours} hours`;
}

/** A digest's window in hours, from its key (`<window start>-<hours>h`); `null` when the
 *  key names none (a digest keyed before keys named their length). */
export function digestHoursOf(key: string): number | null {
  const match = /-(\d+)h$/.exec(key);
  return match ? Number(match[1]) : null;
}

/** The newest digest over `hours`, or one whose key names no window. Never a digest of
 *  another length: a 30-day digest under a picker that says 24h reads as a day's. */
export function digestFor(
  notes: readonly InsightNote[] | undefined,
  hours: number
): InsightNote | null {
  return (
    notes?.find((n) => {
      const h = digestHoursOf(n.key);
      return h === null || h === hours;
    }) ?? null
  );
}

/**
 * What a digest or an answer was drawn from (`coverage` in its body): the server reads at
 * most the window's newest sessions, and browser errors over a span of their own.
 */
export type Coverage = {
  sessionsRead: number;
  /** More sessions were in the window than were read. */
  capped: boolean;
  /** When the oldest session read started, Unix ms. */
  oldestMs: number | null;
  /** How far back the browser errors read go; 0 when none were read. */
  errorsHours: number | null;
};

/** A note body's coverage, or `null` when it does not say (written before it was kept). */
export function coverageOf(body: unknown): Coverage | null {
  const c = record(record(body)?.coverage);
  const sessionsRead = count(c?.sessionsRead);
  if (!c || sessionsRead === null) return null;
  return {
    sessionsRead,
    capped: c.capped === true,
    oldestMs: count(c.oldestMs),
    errorsHours: count(c.errorsHours)
  };
}

function sessionsSentence({ sessionsRead: n, capped, oldestMs }: Coverage): string {
  if (capped) {
    const back =
      oldestMs === null ? "" : `, back to ${formatDate(new Date(oldestMs).toISOString())}`;
    return `Read the newest ${n.toLocaleString()} sessions only${back}: older ones in the window were left out.`;
  }
  if (n === 0) return "No session in the window was read.";
  return n === 1
    ? "Read the one session of the window."
    : `Read all ${n.toLocaleString()} sessions of the window.`;
}

/** What a note was drawn from, in words: which sessions, and which browser errors. */
export function coverageLine(coverage: Coverage): string {
  const sessions = sessionsSentence(coverage);
  const { errorsHours } = coverage;
  if (errorsHours === null) return sessions;
  return errorsHours === 0
    ? `${sessions} No browser errors were read.`
    : `${sessions} Browser errors: the last ${hoursPhrase(errorsHours)}.`;
}

/** How much of a recording a session summary read (`extent` in its body). */
export type Extent = { chunks: number; durationMs: number };

/** A session note body's extent, or `null` when it does not say. */
export function extentOf(body: unknown): Extent | null {
  const e = record(record(body)?.extent);
  const chunks = count(e?.chunks);
  const durationMs = count(e?.durationMs);
  return chunks === null || durationMs === null ? null : { chunks, durationMs };
}

/** How much of the recording a summary covers, said under it. */
export function extentLine(
  extent: Extent | null,
  now: { chunks: number; durationMs: number } | null
): string {
  if (!extent) return "How much of the session this covers is unknown.";
  const read = formatClock(extent.durationMs);
  if (!now) return `Covers the first ${read}.`;
  return extent.chunks >= now.chunks
    ? `Covers all ${read} recorded.`
    : `Covers the first ${read} of ${formatClock(now.durationMs)}.`;
}

/** A recording with no chunk for this long has ended, as far as anyone can tell. */
export const ENDED_AFTER_MS = 2 * 60_000;
/** Growth that makes a summary worth writing again: a quarter more chunks, or five more minutes. */
const REGROW_SHARE = 0.25;
const REGROW_MS = 5 * 60_000;

/**
 * Whether a summary that read `extent` is worth writing again for the recording as it is
 * `now`: it has grown by a quarter or by five minutes, or it has ended with more than the
 * summary read. A summary that does not say what it read is never offered again, since
 * nothing tells whether it would differ.
 */
export function summarizeAgain(
  extent: Extent | null,
  now: { chunks: number; durationMs: number; endedAt: string } | null,
  nowMs: number
): boolean {
  if (!extent || !now || now.chunks <= extent.chunks) return false;
  const ended = nowMs - Date.parse(now.endedAt) >= ENDED_AFTER_MS;
  return (
    ended ||
    now.chunks >= extent.chunks * (1 + REGROW_SHARE) ||
    now.durationMs - extent.durationMs >= REGROW_MS
  );
}
