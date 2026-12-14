import type { InsightNote } from "@/services/api/appInsightsAi";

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
