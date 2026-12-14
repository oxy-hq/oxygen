import { describe, expect, it } from "vitest";
import type { ReplaySummary } from "@/services/api/appReplays";
import { hasProblems, orderRecordings, shownRecordings } from "./recordingsView";

const replay = (id: string, over: Partial<ReplaySummary> = {}): ReplaySummary =>
  ({
    recordingId: id,
    rageClicks: 0,
    errors: 0,
    networkErrors: 0,
    deadClicks: 0,
    score: 0,
    ...over
  }) as ReplaySummary;

describe("hasProblems", () => {
  it("counts any rage click, error, failed request or dead click", () => {
    expect(hasProblems(replay("a"))).toBe(false);
    expect(hasProblems(replay("a", { rageClicks: 1 }))).toBe(true);
    expect(hasProblems(replay("a", { networkErrors: 2 }))).toBe(true);
    expect(hasProblems(replay("a", { deadClicks: 1 }))).toBe(true);
  });
});

describe("orderRecordings", () => {
  const newestFirst = [
    replay("new", { score: 10 }),
    replay("mid", { score: 50 }),
    replay("old", { score: 10 }),
    replay("oldest", { score: 100 })
  ];

  it("keeps the server's newest-first order", () => {
    expect(orderRecordings(newestFirst, "newest").map((r) => r.recordingId)).toEqual([
      "new",
      "mid",
      "old",
      "oldest"
    ]);
  });

  it("puts the highest score first, and the newer of two equal scores", () => {
    expect(orderRecordings(newestFirst, "worth").map((r) => r.recordingId)).toEqual([
      "oldest",
      "mid",
      "new",
      "old"
    ]);
  });

  it("does not reorder the list it was given", () => {
    orderRecordings(newestFirst, "worth");
    expect(newestFirst[0].recordingId).toBe("new");
  });
});

describe("shownRecordings", () => {
  it("narrows before it orders", () => {
    const list = [
      replay("calm"),
      replay("dead", { deadClicks: 1, score: 8 }),
      replay("rage", { rageClicks: 1, score: 25 })
    ];
    expect(
      shownRecordings(list, { problemsOnly: true, order: "worth" }).map((r) => r.recordingId)
    ).toEqual(["rage", "dead"]);
  });
});
