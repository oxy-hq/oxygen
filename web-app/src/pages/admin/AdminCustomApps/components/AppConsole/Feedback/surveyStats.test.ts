import { describe, expect, it } from "vitest";
import type { EventOccurrenceRow } from "@/services/api/customApps";
import { definitionsOf } from "./surveyDefinitions";
import { formatNps, inferKind, npsOf, surveyRowOf, surveysOf } from "./surveyStats";

/** `oxy-app.json` declaring one survey, its questions typed as given, in that order. */
const defined = (survey: string, questions: Record<string, string>) =>
  definitionsOf({
    schemaVersion: 2,
    insights: {
      surveys: [
        {
          id: survey,
          questions: Object.entries(questions).map(([id, type]) => ({ id, type, prompt: id }))
        }
      ]
    }
  });

let n = 0;
const row = (
  payload: Record<string, unknown>,
  at = "2026-11-30T10:00:00Z",
  user = "ana@acme.test"
): EventOccurrenceRow => {
  n += 1;
  return { id: `e-${n}`, event_name: "oxy-survey", user_email: user, payload, occurred_at: at };
};
const answer = (
  answers: Record<string, unknown>,
  over: Record<string, unknown> = {},
  at?: string
) =>
  row(
    { survey: "ease", answers, dismissed: false, path: "/checklists", recordingId: "", ...over },
    at
  );

describe("inferKind, for a question no definition names", () => {
  it("names a type only when the answers fit no other", () => {
    // Past 5, or a 0 beside 2–5: only NPS sends those.
    expect(inferKind([9, 10, 3])).toBe("nps");
    expect(inferKind([0, 2, 4])).toBe("nps");
    expect(inferKind([6, 7, 8])).toBe("nps");
    // true / false: only thumbs (an older widget) sends those.
    expect(inferKind([true, false])).toBe("thumbs");
    expect(inferKind([true, 1, 0])).toBe("thumbs");
    // Any text: a typed answer or a choice.
    expect(inferKind(["slow photos", "fine"])).toBe("text");
    expect(inferKind([3, "fine"])).toBe("text");
  });

  it("never reads only 0s and 1s as thumbs: one star, a thumbs up and an NPS of 1 are all 1", () => {
    expect(inferKind([1])).toBe("values");
    expect(inferKind([1, 1])).toBe("values");
    expect(inferKind([0])).toBe("values");
    expect(inferKind([1, 0, 1])).toBe("values");
  });

  it("leaves 1–5 untyped too: stars, or an NPS of only detractors", () => {
    expect(inferKind([1, 3, 5, 4])).toBe("values");
    expect(inferKind([2])).toBe("values");
  });

  it("reads answers no scale sends as values, and no answers as nothing", () => {
    expect(inferKind([true, 5])).toBe("values");
    expect(inferKind([4.5])).toBe("values");
    expect(inferKind([])).toBeNull();
  });
});

describe("npsOf", () => {
  it("is % promoters minus % detractors, with passives in neither", () => {
    // 3 promoters, 2 passives, 5 detractors of 10: 30 − 50.
    expect(npsOf([10, 9, 9, 8, 7, 6, 5, 0, 3, 1])).toEqual({
      score: -20,
      promoters: 3,
      passives: 2,
      detractors: 5
    });
    expect(npsOf([10, 10]).score).toBe(100);
    expect(npsOf([7, 8]).score).toBe(0);
  });

  it("is 0 for no answers rather than NaN", () => {
    expect(npsOf([]).score).toBe(0);
  });

  it("formats with its sign", () => {
    expect(formatNps(23)).toBe("+23");
    expect(formatNps(-5)).toBe("-5");
    expect(formatNps(0)).toBe("0");
  });
});

describe("surveyRowOf", () => {
  it("keeps only values a survey can send, and refuses a row with no survey", () => {
    const parsed = surveyRowOf(answer({ ease: 4, why: "slow", nested: { a: 1 }, bad: null }));
    expect(parsed?.answers).toEqual({ ease: 4, why: "slow" });
    expect(surveyRowOf(row({ answers: { ease: 4 } }))).toBeNull();
  });
});

describe("surveysOf", () => {
  it("reads a row exactly as the activity route returns one", () => {
    // Shape seen on a local stack: GET /api/customer-apps/{id}/activity/events?event_name=oxy-survey.
    const real: EventOccurrenceRow = {
      id: "ev-1",
      event_name: "oxy-survey",
      user_email: "ana@acme.test",
      occurred_at: "2026-11-30T14:14:03.209806Z",
      payload: {
        path: "/store",
        survey: "pulse-useful",
        answers: { better: "Faster store pages, please", recommend: 6 },
        dismissed: false,
        recordingId: "1a6f57bc-0000-4000-8000-000000000000"
      }
    };
    const [survey] = surveysOf([real]);
    expect(survey).toMatchObject({ id: "pulse-useful", shown: 1, responses: 1, dismissed: 0 });
    expect(survey.questions.find((q) => q.id === "recommend")).toMatchObject({
      kind: "nps",
      score: -100,
      detractors: 1
    });
    const better = survey.questions.find((q) => q.id === "better");
    if (better?.kind !== "text") throw new Error("not text");
    expect(better.answers[0]).toMatchObject({
      text: "Faster store pages, please",
      path: "/store",
      recordingId: "1a6f57bc-0000-4000-8000-000000000000",
      at: "2026-11-30T14:14:03.209806Z"
    });
  });

  it("sums each question by its defined kind", () => {
    const [survey] = surveysOf(
      [
        answer({ ease: 5, why: "fine", liked: 1 }, {}, "2026-11-30T09:00:00Z"),
        answer(
          { ease: 2, why: "slow photos", liked: 0 },
          { recordingId: "r-9" },
          "2026-11-30T11:00:00Z"
        ),
        answer({ ease: 2 }, {}, "2026-11-30T10:00:00Z")
      ],
      defined("ease", { ease: "stars", why: "text", liked: "thumbs" })
    );
    expect(survey.shown).toBe(3);
    const ease = survey.questions.find((q) => q.id === "ease");
    expect(ease).toMatchObject({
      kind: "stars",
      source: "definition",
      answered: 3,
      average: 3,
      distribution: [0, 2, 0, 0, 1]
    });
    expect(survey.questions.find((q) => q.id === "liked")).toMatchObject({
      kind: "thumbs",
      up: 1,
      upShare: 0.5
    });
    const why = survey.questions.find((q) => q.id === "why");
    expect(why?.kind).toBe("text");
    if (why?.kind !== "text") throw new Error("not text");
    // Newest first, with where it was given and the recording it was given in.
    expect(why.answers.map((a) => [a.text, a.recordingId])).toEqual([
      ["slow photos", "r-9"],
      ["fine", ""]
    ]);
  });

  it("gives an NPS question its score and an 11-step distribution", () => {
    const [survey] = surveysOf([answer({ nps: 10 }), answer({ nps: 9 }), answer({ nps: 0 })]);
    expect(survey.questions[0]).toMatchObject({
      kind: "nps",
      score: 33,
      promoters: 2,
      detractors: 1
    });
    if (survey.questions[0].kind !== "nps") throw new Error("not nps");
    expect(survey.questions[0].distribution).toHaveLength(11);
    expect(survey.questions[0].distribution[10]).toBe(1);
  });

  it("counts a survey everyone closed: all dismissed, no questions to sum", () => {
    const [survey] = surveysOf([answer({}, { dismissed: true }), answer({}, { dismissed: true })]);
    expect(survey).toMatchObject({ shown: 2, responses: 0, dismissed: 2, dismissedShare: 1 });
    expect(survey.questions).toEqual([]);
  });

  it("keeps the answers a person gave before closing", () => {
    const [survey] = surveysOf(
      [answer({ ease: 4 }, { dismissed: true }), answer({ ease: 2 })],
      defined("ease", { ease: "stars" })
    );
    expect(survey.responses).toBe(1);
    expect(survey.questions[0]).toMatchObject({ kind: "stars", answered: 2 });
  });

  it("lists the most answered survey first, and nothing for no rows", () => {
    const surveys = surveysOf([
      row({ survey: "b", answers: { q: 1 } }),
      row({ survey: "a", answers: { q: 1 } }),
      row({ survey: "a", answers: { q: 0 } })
    ]);
    expect(surveys.map((s) => s.id)).toEqual(["a", "b"]);
    expect(surveysOf([])).toEqual([]);
  });
});

describe("surveysOf with the survey's definition", () => {
  const only = (rows: EventOccurrenceRow[], questions: Record<string, string>) =>
    surveysOf(rows, defined("ease", questions))[0].questions;

  it("reads one star as one star, not a thumbs up", () => {
    const [q] = only([answer({ ease: 1 })], { ease: "stars" });
    expect(q).toMatchObject({
      kind: "stars",
      source: "definition",
      answered: 1,
      average: 1,
      distribution: [1, 0, 0, 0, 0]
    });
  });

  it("reads an NPS answered only 0 and 1 as two detractors", () => {
    const [q] = only([answer({ ease: 0 }), answer({ ease: 1 })], { ease: "nps" });
    expect(q).toMatchObject({ kind: "nps", score: -100, detractors: 2, answered: 2 });
  });

  it("reads thumbs as thumbs, 1 / 0 and an older widget's true / false alike", () => {
    const [q] = only([answer({ ease: 1 }), answer({ ease: 0 }), answer({ ease: true })], {
      ease: "thumbs"
    });
    expect(q).toMatchObject({ kind: "thumbs", up: 2, answered: 3 });
  });

  it("lists a choice's answers, like text", () => {
    const [q] = only([answer({ ease: "Photos" })], { ease: "choice" });
    expect(q.kind).toBe("text");
    if (q.kind !== "text") throw new Error("not text");
    expect(q.answers.map((a) => a.text)).toEqual(["Photos"]);
  });

  it("reads a text question's answers as typed", () => {
    const [q] = only([answer({ ease: "fine" }), answer({ ease: "  " })], { ease: "text" });
    expect(q).toMatchObject({ kind: "text", answered: 1 });
  });

  it("leaves out an answer the question's type cannot send, given to an earlier version", () => {
    const [q] = only([answer({ ease: 4 }), answer({ ease: "was text once" })], {
      ease: "stars"
    });
    expect(q).toMatchObject({ kind: "stars", answered: 1, average: 4 });
  });

  it("reads the answers when none fit the defined type", () => {
    const [q] = only([answer({ ease: "was text once" })], { ease: "stars" });
    expect(q).toMatchObject({ kind: "text", source: "answers" });
  });

  it("asks in the definition's order, then the questions it no longer declares", () => {
    const questions = only([answer({ old: 1, why: "slow", ease: 9 })], {
      ease: "nps",
      why: "text"
    });
    expect(questions.map((q) => [q.id, q.kind, q.source])).toEqual([
      ["ease", "nps", "definition"],
      ["why", "text", "definition"],
      ["old", "values", "answers"]
    ]);
  });

  it("says a question is still declared when none of its answers fit its type now", () => {
    // `ease` was NPS, answered 0 twice, and is stars now: no answer fits stars.
    const [q] = only([answer({ ease: 0 }), answer({ ease: 0 })], { ease: "stars" });
    expect(q).toMatchObject({ kind: "values", source: "answers", declared: true });
  });

  it("does not say whether a question is declared when the file could not be read", () => {
    const [survey] = surveysOf([answer({ ease: 1 })], null);
    expect(survey.questions[0]).toMatchObject({ kind: "values", declared: null });
  });

  it("shows a survey the app no longer declares as its answers allow", () => {
    const [survey] = surveysOf([answer({ ease: 1 })], defined("another", { ease: "stars" }));
    expect(survey.questions[0]).toMatchObject({
      kind: "values",
      source: "answers",
      counts: [{ value: "1", n: 1 }],
      declared: false
    });
  });

  it("counts each value given, numbers in order, for answers whose type cannot be told", () => {
    const [survey] = surveysOf([answer({ q: 1 }), answer({ q: 0 }), answer({ q: 1 })]);
    expect(survey.questions[0]).toMatchObject({
      kind: "values",
      answered: 3,
      counts: [
        { value: "0", n: 1 },
        { value: "1", n: 2 }
      ]
    });
  });
});
