import { describe, expect, it } from "vitest";
import { definitionsOf, NO_DEFINITIONS } from "./surveyDefinitions";

describe("definitionsOf", () => {
  it("reads each survey's questions and their types, in order", () => {
    // The shape `survey_defs.rs` documents, with a trigger and a follow-up question.
    const definitions = definitionsOf({
      schemaVersion: 2,
      slug: "ops",
      insights: {
        replay: true,
        surveys: [
          {
            id: "checklist-ease",
            trigger: { screen: "/checklists", delaySeconds: 5 },
            questions: [
              { id: "ease", type: "stars", prompt: "How easy was today's checklist?" },
              {
                id: "why",
                type: "text",
                prompt: "What made it hard?",
                showIf: { question: "ease", atMost: 3 }
              }
            ]
          },
          { id: "pulse", questions: [{ id: "recommend", type: "nps", prompt: "Recommend?" }] }
        ]
      }
    });
    expect([...definitions]).toEqual([
      [
        "checklist-ease",
        [
          { id: "ease", kind: "stars" },
          { id: "why", kind: "text" }
        ]
      ],
      ["pulse", [{ id: "recommend", kind: "nps" }]]
    ]);
  });

  it("knows every type the platform does, and leaves out a question it does not", () => {
    const definitions = definitionsOf({
      insights: {
        surveys: [
          {
            id: "s",
            questions: [
              { id: "a", type: "nps" },
              { id: "b", type: "stars" },
              { id: "c", type: "thumbs" },
              { id: "d", type: "choice", options: ["x", "y"] },
              { id: "e", type: "text" },
              { id: "f", type: "slider" },
              { id: "", type: "nps" },
              { type: "nps" },
              { id: "a", type: "text" }
            ]
          }
        ]
      }
    });
    expect(definitions.get("s")?.map((q) => `${q.id}:${q.kind}`)).toEqual([
      "a:nps",
      "b:stars",
      "c:thumbs",
      "d:choice",
      "e:text"
    ]);
  });

  it("is no surveys for a file that is not a manifest, or declares none", () => {
    expect(definitionsOf(null)).toBe(NO_DEFINITIONS);
    expect(definitionsOf("<!doctype html>")).toBe(NO_DEFINITIONS);
    expect(definitionsOf({ schemaVersion: 2 })).toBe(NO_DEFINITIONS);
    expect(definitionsOf({ insights: { surveys: {} } })).toBe(NO_DEFINITIONS);
    expect(definitionsOf({ insights: { surveys: [{ questions: [] }, 7] } }).size).toBe(0);
  });
});
