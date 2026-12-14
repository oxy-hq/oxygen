import { describe, expect, it } from "vitest";
import type { InsightNote } from "@/services/api/appInsightsAi";
import {
  arrivedNote,
  askBodyOf,
  digestBodyOf,
  parseClock,
  reasonOf,
  sessionBodyOf
} from "./insightNotes";

const note = (createdAt: string, over: Partial<InsightNote> = {}): InsightNote => ({
  kind: "session",
  key: "r-1",
  createdAt,
  model: "m",
  status: "done",
  body: {},
  ...over
});

describe("parseClock", () => {
  it("reads the player's clock", () => {
    expect(parseClock("0:41")).toBe(41_000);
    expect(parseClock("12:05")).toBe(725_000);
    expect(parseClock("1:02:05")).toBe(3_725_000);
  });

  it("refuses anything else", () => {
    expect(parseClock("")).toBeNull();
    expect(parseClock("41")).toBeNull();
    expect(parseClock("1:75")).toBeNull();
    expect(parseClock("a:bc")).toBeNull();
    expect(parseClock("1:2:3:4")).toBeNull();
  });
});

describe("sessionBodyOf", () => {
  it("reads the summary and timed notes, dropping empty notes", () => {
    expect(
      sessionBodyOf({
        summary: " Filled the checklist. ",
        notes: [
          { at: "0:41", note: "Upload failed." },
          { at: "1:00", note: "" },
          { at: "soon", note: "No time." },
          "junk"
        ]
      })
    ).toEqual({
      summary: "Filled the checklist.",
      notes: [
        { at: "0:41", atMs: 41_000, note: "Upload failed." },
        { at: "soon", atMs: null, note: "No time." }
      ]
    });
  });

  it("is nothing without a summary", () => {
    expect(sessionBodyOf({ notes: [] })).toBeNull();
    expect(sessionBodyOf(null)).toBeNull();
    expect(sessionBodyOf("text")).toBeNull();
  });
});

describe("digestBodyOf and askBodyOf", () => {
  it("reads findings with their screen and cited sessions", () => {
    expect(
      digestBodyOf({
        headline: "Mostly smooth.",
        findings: [
          {
            title: "Upload fails",
            detail: "On /photos.",
            screen: "/photos",
            sessions: ["a", 3, ""]
          },
          { title: "", detail: "" }
        ]
      })
    ).toEqual({
      headline: "Mostly smooth.",
      findings: [
        { title: "Upload fails", detail: "On /photos.", screen: "/photos", sessions: ["a"] }
      ]
    });
    expect(digestBodyOf({ findings: [] })).toBeNull();
  });

  it("reads an answer and its sessions", () => {
    expect(askBodyOf({ answer: "Yes.", sessions: ["a"] })).toEqual({
      answer: "Yes.",
      sessions: ["a"]
    });
    expect(askBodyOf({ answer: "Yes." })).toEqual({ answer: "Yes.", sessions: [] });
    expect(askBodyOf({ sessions: ["a"] })).toBeNull();
  });
});

describe("reasonOf", () => {
  it("says why a note was not written, in its own words when it has them", () => {
    expect(reasonOf(note("t", { status: "failed", body: { reason: "the call failed" } }))).toBe(
      "the call failed"
    );
    expect(reasonOf(note("t", { status: "skipped", body: null }))).toBe("It was skipped.");
    expect(reasonOf(note("t"))).toBeNull();
  });
});

describe("arrivedNote", () => {
  it("waits past the note the subject already had", () => {
    expect(arrivedNote([note("old")], "old")).toBeNull();
    expect(arrivedNote([note("new"), note("old")], "old")?.createdAt).toBe("new");
  });

  it("takes any note under a fresh key, and nothing before one exists", () => {
    expect(arrivedNote([note("first")], null)?.createdAt).toBe("first");
    expect(arrivedNote([], null)).toBeNull();
    expect(arrivedNote(undefined, null)).toBeNull();
  });
});
