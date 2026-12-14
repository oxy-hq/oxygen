import { describe, expect, it } from "vitest";
import type { EventOccurrenceRow } from "@/services/api/customApps";
import { formatNps, inferKind, npsOf, surveyRowOf, surveysOf } from "./surveyStats";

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

describe("inferKind", () => {
  it("reads the widget's scales off the answers", () => {
    expect(inferKind([9, 10, 3])).toBe("nps");
    expect(inferKind([0, 2, 4])).toBe("nps");
    expect(inferKind([6, 7, 8])).toBe("nps");
    expect(inferKind([1, 3, 5, 4])).toBe("stars");
    expect(inferKind([1, 0, 1])).toBe("thumbs");
    expect(inferKind([true, false])).toBe("thumbs");
    expect(inferKind([true, 1, 0])).toBe("thumbs");
    expect(inferKind(["slow photos", "fine"])).toBe("text");
    expect(inferKind([3, "fine"])).toBe("text");
  });

  it("reads all ones as thumbs up, and no answers as nothing", () => {
    expect(inferKind([1, 1])).toBe("thumbs");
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

  it("sums each question by its kind", () => {
    const [survey] = surveysOf([
      answer({ ease: 5, why: "fine", liked: 1 }, {}, "2026-11-30T09:00:00Z"),
      answer(
        { ease: 2, why: "slow photos", liked: 0 },
        { recordingId: "r-9" },
        "2026-11-30T11:00:00Z"
      ),
      answer({ ease: 2 }, {}, "2026-11-30T10:00:00Z")
    ]);
    expect(survey.shown).toBe(3);
    const ease = survey.questions.find((q) => q.id === "ease");
    expect(ease).toMatchObject({
      kind: "stars",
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
    const [survey] = surveysOf([answer({ ease: 4 }, { dismissed: true }), answer({ ease: 2 })]);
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
