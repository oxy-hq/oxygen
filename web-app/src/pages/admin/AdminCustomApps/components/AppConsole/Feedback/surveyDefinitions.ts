/**
 * The surveys an app declares, as `insights.surveys` in its `oxy-app.json`
 * (`crates/custom-apps/core/src/bundles/survey_defs.rs`): what each question is. A
 * stored answer carries only its values, and the widget sends 1 for one star, for a
 * thumbs up and for an NPS of 1 alike, so a question's type is read from here wherever
 * the app still declares it. Pure.
 */

/** The question types `oxy-app.json` can give (`QUESTION_TYPES` in `survey_defs.rs`). */
export type DefinedKind = "nps" | "stars" | "thumbs" | "choice" | "text";

const DEFINED_KINDS: readonly string[] = ["nps", "stars", "thumbs", "choice", "text"];

export type DefinedQuestion = { id: string; kind: DefinedKind };

/** Survey id to its questions, in the order the survey asks them. */
export type SurveyDefinitions = ReadonlyMap<string, readonly DefinedQuestion[]>;

export const NO_DEFINITIONS: SurveyDefinitions = new Map();

const record = (value: unknown): Record<string, unknown> | null =>
  typeof value === "object" && value !== null && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;

const isDefinedKind = (value: unknown): value is DefinedKind =>
  typeof value === "string" && DEFINED_KINDS.includes(value);

function questionsOf(value: unknown): DefinedQuestion[] {
  if (!Array.isArray(value)) return [];
  const out: DefinedQuestion[] = [];
  for (const item of value) {
    const q = record(item);
    if (typeof q?.id !== "string" || !q.id || !isDefinedKind(q.type)) continue;
    if (out.some((seen) => seen.id === q.id)) continue;
    out.push({ id: q.id, kind: q.type });
  }
  return out;
}

/**
 * The surveys in a parsed `oxy-app.json`. Read loosely, since the file is the app's: a
 * survey without an id, or a question without an id or with a type the platform does
 * not know, is left out (the server drops those at publish, so they were never shown),
 * and anything that is not a manifest is no surveys at all.
 */
export function definitionsOf(manifest: unknown): SurveyDefinitions {
  const surveys = record(record(manifest)?.insights)?.surveys;
  if (!Array.isArray(surveys)) return NO_DEFINITIONS;
  const out = new Map<string, DefinedQuestion[]>();
  for (const item of surveys) {
    const s = record(item);
    if (typeof s?.id !== "string" || !s.id || out.has(s.id)) continue;
    out.set(s.id, questionsOf(s.questions));
  }
  return out;
}
