import type { EventOccurrenceRow } from "@/services/api/customApps";
import { type DefinedKind, NO_DEFINITIONS, type SurveyDefinitions } from "./surveyDefinitions";

/**
 * Survey answers, summed per survey and per question. Pure.
 *
 * An answer is stored as the usage event `oxy-survey` with only its values, so a
 * question's type comes from the survey's definition in `oxy-app.json`
 * (`surveyDefinitions.ts`) wherever the app still declares it. The widget sends 0–10
 * for NPS, 1–5 for stars, 1 / 0 (true / false from older widgets) for thumbs, and text
 * for a typed answer or a choice, so 1 is one star, a thumbs up or an NPS of 1 alike:
 * only a question no definition names is read off its answers (`inferKind`).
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

/** `values`: answers whose type cannot be told, shown as given. */
export type QuestionKind = "nps" | "stars" | "thumbs" | "text" | "values";

/** Where a question's type came from: the survey's definition, or its answers. */
export type KindSource = "definition" | "answers";

export type TextAnswer = Pick<SurveyAnswerRow, "id" | "at" | "user" | "path" | "recordingId"> & {
  text: string;
};

type QuestionBase = { id: string; answered: number; source: KindSource };

export type QuestionStats = QuestionBase &
  (
    | ({ kind: "nps"; distribution: number[] } & Nps)
    | { kind: "stars"; average: number; distribution: number[] }
    | { kind: "thumbs"; up: number; upShare: number }
    | { kind: "text"; answers: TextAnswer[] }
    | {
        kind: "values";
        counts: { value: string; n: number }[];
        /**
         * Whether the app's `oxy-app.json` names the question now (so none of its answers
         * fit the type it gives); `null` when that file could not be read.
         */
        declared: boolean | null;
      }
  );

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

const isWhole = (v: SurveyValue): v is number => typeof v === "number" && Number.isInteger(v);

type SummedKind = Exclude<QuestionKind, "values">;

/** What the widget can send for each type. */
const FITS: Record<SummedKind, (v: SurveyValue) => boolean> = {
  nps: (v) => isWhole(v) && v >= 0 && v <= 10,
  stars: (v) => isWhole(v) && v >= 1 && v <= 5,
  thumbs: (v) => typeof v === "boolean" || v === 0 || v === 1,
  text: (v) => typeof v === "string"
};

const SCALES = ["nps", "stars", "thumbs"] as const;

/**
 * A question's type from its answers alone, for a question no definition names (an old
 * or removed survey). A type is named only when the answers rule out every other. Any
 * text is text (a typed answer or a choice); otherwise the type is the one scale (NPS
 * 0–10, stars 1–5, thumbs 1 / 0 or true / false) that every answer fits. So NPS needs a
 * number past 5 or a 0 beside 2–5, and thumbs a true / false. Numbers within 1–5, or only
 * 0s and 1s, fit more than one scale (one star, a thumbs up and an NPS of 1 are all 1):
 * those are `values`, shown as given, never guessed.
 */
export function inferKind(values: readonly SurveyValue[]): QuestionKind | null {
  if (values.length === 0) return null;
  if (values.some((v) => typeof v === "string")) return "text";
  const fitting = SCALES.filter((kind) => values.every(FITS[kind]));
  return fitting.length === 1 ? fitting[0] : "values";
}

/** How the page sums a defined type: a choice is listed as its answers, like text. */
const summedAs = (kind: DefinedKind): SummedKind => (kind === "choice" ? "text" : kind);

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

type KindRead = { kind: QuestionKind; source: KindSource; rows: SurveyAnswerRow[] };

/**
 * A question's type, and the answers summed under it. A defined type sums the answers
 * that fit it: one given to an earlier version of the question, as another type, is left
 * out. With no definition, or none of its answers fitting it, the type is read off the
 * answers (`inferKind`).
 */
function kindOf(id: string, answered: SurveyAnswerRow[], defined?: DefinedKind): KindRead | null {
  if (defined) {
    const kind = summedAs(defined);
    const fit = answered.filter((r) => FITS[kind](r.answers[id]));
    if (fit.length > 0) return { kind, source: "definition", rows: fit };
  }
  const kind = inferKind(answered.map((r) => r.answers[id]));
  return kind ? { kind, source: "answers", rows: answered } : null;
}

/** Typed answers, newest first, with where each was given and its recording. */
const textAnswers = (id: string, rows: readonly SurveyAnswerRow[]): TextAnswer[] =>
  rows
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

/** Each value given and how often: numbers in order, then false and true. */
function valueCounts(values: readonly SurveyValue[]): { value: string; n: number }[] {
  const byValue = new Map<SurveyValue, number>();
  for (const v of values) byValue.set(v, (byValue.get(v) ?? 0) + 1);
  const rank = (v: SurveyValue) => (typeof v === "number" ? 0 : 1);
  return [...byValue]
    .sort(([a], [b]) => rank(a) - rank(b) || Number(a) - Number(b))
    .map(([v, n]) => ({ value: String(v), n }));
}

function questionStats(
  id: string,
  rows: readonly SurveyAnswerRow[],
  defined: DefinedKind | undefined,
  known: boolean
): QuestionStats | null {
  const read = kindOf(
    id,
    rows.filter((r) => r.answers[id] !== undefined),
    defined
  );
  if (!read) return null;
  const values = read.rows.map((r) => r.answers[id]);
  const base = { id, source: read.source, answered: values.length };
  switch (read.kind) {
    case "nps": {
      const scores = values as number[];
      return { ...base, kind: "nps", distribution: counts(scores, 0, 10), ...npsOf(scores) };
    }
    case "stars": {
      const stars = values as number[];
      const average = stars.reduce((a, b) => a + b, 0) / stars.length;
      return { ...base, kind: "stars", average, distribution: counts(stars, 1, 5) };
    }
    case "thumbs": {
      const up = values.filter((v) => v === true || v === 1).length;
      return { ...base, kind: "thumbs", up, upShare: up / values.length };
    }
    case "text": {
      const answers = textAnswers(id, read.rows);
      return { ...base, kind: "text", answered: answers.length, answers };
    }
    case "values":
      return {
        ...base,
        kind: "values",
        counts: valueCounts(values),
        declared: known ? !!defined : null
      };
  }
}

/**
 * Every survey answered in `rows`, the most answered first. A survey's questions come in
 * the order its definition asks them, then any it no longer declares in the order first
 * seen; each is summed by its defined type (`definitions`, from `oxy-app.json`) or, for
 * a question no definition names, by the type its answers show. `definitions` is `null`
 * when `oxy-app.json` could not be read: every question is then read from its answers.
 */
export function surveysOf(
  rows: readonly EventOccurrenceRow[],
  definitions: SurveyDefinitions | null = NO_DEFINITIONS
): SurveySummary[] {
  const known = definitions !== null;
  const bySurvey = new Map<string, SurveyAnswerRow[]>();
  for (const row of rows) {
    const answer = surveyRowOf(row);
    if (!answer) continue;
    bySurvey.set(answer.survey, [...(bySurvey.get(answer.survey) ?? []), answer]);
  }
  return [...bySurvey]
    .map(([id, answers]) => {
      const defined = definitions?.get(id) ?? [];
      const seen = [...new Set(answers.flatMap((a) => Object.keys(a.answers)))];
      const questionIds = [
        ...defined.map((q) => q.id).filter((q) => seen.includes(q)),
        ...seen.filter((q) => !defined.some((d) => d.id === q))
      ];
      const dismissed = answers.filter((a) => a.dismissed).length;
      return {
        id,
        shown: answers.length,
        responses: answers.length - dismissed,
        dismissed,
        dismissedShare: dismissed / answers.length,
        questions: questionIds
          .map((q) => questionStats(q, answers, defined.find((d) => d.id === q)?.kind, known))
          .filter((q): q is QuestionStats => q !== null)
      };
    })
    .sort((a, b) => b.shown - a.shown || a.id.localeCompare(b.id));
}

/** "+23", "-5", "0": an NPS reads with its sign. */
export const formatNps = (score: number): string => (score > 0 ? `+${score}` : String(score));
