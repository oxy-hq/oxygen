import { describe, expect, it } from "vitest";
import { formatDate } from "@/libs/utils/date";
import type { InsightNote } from "@/services/api/appInsightsAi";
import {
  arrivedNote,
  askBodyOf,
  coverageLine,
  coverageOf,
  digestBodyOf,
  digestFor,
  digestHoursOf,
  ENDED_AFTER_MS,
  extentLine,
  extentOf,
  hoursPhrase,
  parseClock,
  reasonOf,
  sessionBodyOf,
  summarizeAgain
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

describe("digestHoursOf and digestFor", () => {
  it("reads a digest's window from its key, and nothing from a key without one", () => {
    expect(digestHoursOf("1797400800-720h")).toBe(720);
    expect(digestHoursOf("1797400800-24h")).toBe(24);
    expect(digestHoursOf("1700000000")).toBeNull();
    expect(digestHoursOf("")).toBeNull();
  });

  it("names a window the way the pickers do, and any other in days or hours", () => {
    expect(hoursPhrase(24)).toBe("24 hours");
    expect(hoursPhrase(168)).toBe("7 days");
    expect(hoursPhrase(720)).toBe("30 days");
    expect(hoursPhrase(48)).toBe("2 days");
    expect(hoursPhrase(1)).toBe("1 hour");
    expect(hoursPhrase(5)).toBe("5 hours");
  });

  it("takes the newest digest of the picked window, never one of another length", () => {
    const notes = [
      note("c", { kind: "digest", key: "300-24h" }),
      note("b", { kind: "digest", key: "200-720h" })
    ];
    expect(digestFor(notes, 720)?.key).toBe("200-720h");
    expect(digestFor(notes, 24)?.key).toBe("300-24h");
    expect(digestFor(notes, 168)).toBeNull();
    // A key that names no window could be any: it is shown, as before.
    expect(digestFor([note("a", { kind: "digest", key: "100" })], 168)?.key).toBe("100");
    expect(digestFor(undefined, 24)).toBeNull();
  });
});

describe("coverageOf and coverageLine", () => {
  const oldestMs = Date.UTC(2026, 10, 30, 10, 0);

  it("reads what a digest or an answer read, and nothing from a body without it", () => {
    expect(
      coverageOf({
        headline: "h",
        coverage: { sessionsRead: 200, capped: true, oldestMs, errorsHours: 168 }
      })
    ).toEqual({ sessionsRead: 200, capped: true, oldestMs, errorsHours: 168 });
    expect(coverageOf({ coverage: { sessionsRead: 12, capped: false } })).toEqual({
      sessionsRead: 12,
      capped: false,
      oldestMs: null,
      errorsHours: null
    });
    expect(coverageOf({ headline: "h" })).toBeNull();
    expect(coverageOf({ coverage: { sessionsRead: "lots" } })).toBeNull();
    expect(coverageOf(null)).toBeNull();
  });

  it("says when only the newest sessions were read, and how far back they go", () => {
    const line = coverageLine({ sessionsRead: 200, capped: true, oldestMs, errorsHours: 168 });
    expect(line).toBe(
      `Read the newest 200 sessions only, back to ${formatDate(new Date(oldestMs).toISOString())}: older ones in the window were left out. Browser errors: the last 7 days.`
    );
  });

  it("says when every session of the window was read, and when no errors were", () => {
    expect(coverageLine({ sessionsRead: 12, capped: false, oldestMs, errorsHours: 24 })).toBe(
      "Read all 12 sessions of the window. Browser errors: the last 24 hours."
    );
    expect(coverageLine({ sessionsRead: 1, capped: false, oldestMs: null, errorsHours: 0 })).toBe(
      "Read the one session of the window. No browser errors were read."
    );
    expect(
      coverageLine({ sessionsRead: 0, capped: false, oldestMs: null, errorsHours: null })
    ).toBe("No session in the window was read.");
  });
});

describe("extentOf and summarizeAgain", () => {
  const now = Date.parse("2026-11-30T12:00:00Z");
  const live = { chunks: 10, durationMs: 60_000, endedAt: "2026-11-30T11:59:50Z" };

  it("reads how much of the recording a summary covers, and nothing from a body without it", () => {
    expect(extentOf({ summary: "s", extent: { chunks: 12, durationMs: 61_000 } })).toEqual({
      chunks: 12,
      durationMs: 61_000
    });
    expect(extentOf({ summary: "s" })).toBeNull();
    expect(extentOf({ extent: { chunks: "x", durationMs: 1 } })).toBeNull();
  });

  it("offers to summarize again once the recording has grown by a quarter", () => {
    const extent = { chunks: 8, durationMs: 50_000 };
    expect(summarizeAgain(extent, { ...live, chunks: 9 }, now)).toBe(false);
    expect(summarizeAgain(extent, { ...live, chunks: 10 }, now)).toBe(true);
  });

  it("offers it once the recording has run five minutes longer, however few chunks it grew by", () => {
    const extent = { chunks: 100, durationMs: 600_000 };
    expect(summarizeAgain(extent, { ...live, chunks: 101, durationMs: 899_000 }, now)).toBe(false);
    expect(summarizeAgain(extent, { ...live, chunks: 101, durationMs: 900_000 }, now)).toBe(true);
  });

  it("offers it once a recording that grew at all has ended", () => {
    const extent = { chunks: 9, durationMs: 59_000 };
    const ended = { ...live, endedAt: new Date(now - ENDED_AFTER_MS).toISOString() };
    expect(summarizeAgain(extent, live, now)).toBe(false);
    expect(summarizeAgain(extent, ended, now)).toBe(true);
    // Ended, and the summary already covers all of it: nothing new to read.
    expect(summarizeAgain({ chunks: 10, durationMs: 60_000 }, ended, now)).toBe(false);
  });

  it("says how much of the recording a summary covers", () => {
    const extent = { chunks: 2, durationMs: 60_000 };
    expect(extentLine(extent, { chunks: 3, durationMs: 252_000 })).toBe(
      "Covers the first 1:00 of 4:12."
    );
    expect(extentLine(extent, { chunks: 2, durationMs: 61_000 })).toBe("Covers all 1:00 recorded.");
    expect(extentLine(extent, null)).toBe("Covers the first 1:00.");
    expect(extentLine(null, { chunks: 3, durationMs: 252_000 })).toBe(
      "How much of the session this covers is unknown."
    );
  });

  it("never offers it without the extent the summary covers, or the recording's", () => {
    expect(summarizeAgain(null, { ...live, chunks: 1000 }, now)).toBe(false);
    expect(summarizeAgain({ chunks: 1, durationMs: 1 }, null, now)).toBe(false);
  });
});
