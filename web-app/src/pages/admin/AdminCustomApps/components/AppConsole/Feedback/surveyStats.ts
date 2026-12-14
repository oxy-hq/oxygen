import type { EventOccurrenceRow } from "@/services/api/customApps";

/**
 * Survey answers, summed per survey and per question. Pure.
 *
 * An answer is stored as the usage event `oxy-survey` with only its values, not the
 * survey's definition, so a question's type is read off what people answered: the
 * widget sends 0–10 for NPS, 1–5 for stars, 1 / 0 (or true / false) for thumbs, and
 * text for a typed answer or a choice.
 */

export type SurveyValue = number | boolean | string;

export type SurveyAnswerRow = {
  id: string;
  at: string;
  user: string;
  survey: string;
  answers: Record<string, SurveyValue>;
  dismissed: boolean;
  path: string;
  recordingId: string;
};

export type QuestionKind = "nps" | "stars" | "thumbs" | "text";

export type TextAnswer = Pick<SurveyAnswerRow, "id" | "at" | "user" | "path" | "recordingId"> & {
  text: string;
};

export type QuestionStats =
  | ({ kind: "nps"; id: string; answered: number; distribution: number[] } & Nps)
  | { kind: "stars"; id: string; answered: number; average: number; distribution: number[] }
  | { kind: "thumbs"; id: string; answered: number; up: number; upShare: number }
  | { kind: "text"; id: string; answered: number; answers: TextAnswer[] };

export type SurveySummary = {
  id: string;
  /** Every time the survey was answered or closed. */
  shown: number;
  /** Answered to the end, not dismissed. */
  responses: number;
  dismissed: number;
  /** `dismissed / shown`. */
  dismissedShare: number;
  questions: QuestionStats[];
};

export type Nps = { score: number; promoters: number; passives: number; detractors: number };

const isValue = (v: unknown): v is SurveyValue =>
  typeof v === "string" || typeof v === "boolean" || (typeof v === "number" && Number.isFinite(v));

/** One stored answer, or `null` for a row that is not one. */
export function surveyRowOf(row: EventOccurrenceRow): SurveyAnswerRow | null {
  const p = row.payload ?? {};
  if (typeof p.survey !== "string" || !p.survey) return null;
  const raw = typeof p.answers === "object" && p.answers !== null ? p.answers : {};
  const answers: Record<string, SurveyValue> = {};
  for (const [key, value] of Object.entries(raw as Record<string, unknown>)) {
    if (isValue(value)) answers[key] = value;
  }
  return {
    id: row.id,
    at: row.occurred_at,
    user: row.user_email,
    survey: p.survey,
    answers,
    dismissed: p.dismissed === true,
    path: typeof p.path === "string" ? p.path : "",
    recordingId: typeof p.recordingId === "string" ? p.recordingId : ""
  };
}

/**
 * A question's type from its answers. Booleans, or numbers that are only ever 0 or 1,
 * are thumbs; other numbers past 5, or a 0, are a 0–10 (NPS) scale; numbers 1–5 are
 * stars; anything with text in it is read as text. Every 1 is read as thumbs up rather
 * than one star: the two cannot be told apart, and a unanimous thumbs-up is the likelier.
 */
export function inferKind(values: readonly SurveyValue[]): QuestionKind | null {
  if (values.length === 0) return null;
  if (values.every((v) => typeof v === "boolean" || v === 0 || v === 1)) return "thumbs";
  if (!values.every((v) => typeof v === "number")) return "text";
  const numbers = values as number[];
  if (Math.max(...numbers) > 5 || numbers.includes(0)) return "nps";
  return "stars";
}

/** Net promoter score: % promoters (9–10) minus % detractors (0–6), rounded. */
export function npsOf(scores: readonly number[]): Nps {
  const promoters = scores.filter((s) => s >= 9).length;
  const detractors = scores.filter((s) => s <= 6).length;
  const passives = scores.length - promoters - detractors;
  const score = scores.length ? Math.round(((promoters - detractors) / scores.length) * 100) : 0;
  return { score, promoters, passives, detractors };
}

const counts = (values: readonly number[], from: number, to: number): number[] =>
  Array.from(
    { length: to - from + 1 },
    (_, i) => values.filter((v) => Math.round(v) === from + i).length
  );

function questionStats(id: string, rows: readonly SurveyAnswerRow[]): QuestionStats | null {
  const answered = rows.filter((r) => r.answers[id] !== undefined);
  const values = answered.map((r) => r.answers[id]);
  const kind = inferKind(values);
  if (kind === "nps") {
    const scores = values as number[];
    return {
      kind,
      id,
      answered: scores.length,
      distribution: counts(scores, 0, 10),
      ...npsOf(scores)
    };
  }
  if (kind === "stars") {
    const stars = values as number[];
    const average = stars.reduce((a, b) => a + b, 0) / stars.length;
    return { kind, id, answered: stars.length, average, distribution: counts(stars, 1, 5) };
  }
  if (kind === "thumbs") {
    const up = values.filter((v) => v === true || v === 1).length;
    return { kind, id, answered: values.length, up, upShare: up / values.length };
  }
  if (kind === "text") {
    const answers = answered
      .map((r) => ({
        id: r.id,
        at: r.at,
        user: r.user,
        path: r.path,
        recordingId: r.recordingId,
        text: String(r.answers[id]).trim()
      }))
      .filter((a) => a.text)
      .sort((a, b) => b.at.localeCompare(a.at));
    return { kind, id, answered: answers.length, answers };
  }
  return null;
}

/** Every survey answered in `rows`, the most answered first; questions in the order first seen. */
export function surveysOf(rows: readonly EventOccurrenceRow[]): SurveySummary[] {
  const bySurvey = new Map<string, SurveyAnswerRow[]>();
  for (const row of rows) {
    const answer = surveyRowOf(row);
    if (!answer) continue;
    bySurvey.set(answer.survey, [...(bySurvey.get(answer.survey) ?? []), answer]);
  }
  return [...bySurvey]
    .map(([id, answers]) => {
      const questionIds = [...new Set(answers.flatMap((a) => Object.keys(a.answers)))];
      const dismissed = answers.filter((a) => a.dismissed).length;
      return {
        id,
        shown: answers.length,
        responses: answers.length - dismissed,
        dismissed,
        dismissedShare: dismissed / answers.length,
        questions: questionIds
          .map((q) => questionStats(q, answers))
          .filter((q): q is QuestionStats => q !== null)
      };
    })
    .sort((a, b) => b.shown - a.shown || a.id.localeCompare(b.id));
}

/** "+23", "-5", "0": an NPS reads with its sign. */
export const formatNps = (score: number): string => (score > 0 ? `+${score}` : String(score));
