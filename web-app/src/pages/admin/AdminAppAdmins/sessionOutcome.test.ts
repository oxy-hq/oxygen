import { describe, expect, it } from "vitest";
import { outcomeText, sessionOutcome } from "./sessionOutcome";

// Pinned: "live" and "expired" are relative to this instant, never the wall clock.
const NOW = new Date("2026-12-20T12:00:00.000Z");
const at = (minutes: number) => new Date(NOW.getTime() + minutes * 60_000).toISOString();

describe("sessionOutcome", () => {
  it("is live while it has time left and nobody ended it", () => {
    expect(sessionOutcome({ expires_at: at(30), ended_at: null }, NOW)).toEqual({ kind: "live" });
  });

  it("is expired once its hour is up without being ended", () => {
    expect(sessionOutcome({ expires_at: at(-1), ended_at: null }, NOW)).toEqual({
      kind: "expired"
    });
    expect(sessionOutcome({ expires_at: at(0) }, NOW)).toEqual({ kind: "expired" });
  });

  it("says ended early when the staff user ended it, even with time left", () => {
    expect(sessionOutcome({ expires_at: at(30), ended_at: at(-5) }, NOW)).toEqual({
      kind: "ended",
      at: at(-5)
    });
  });

  it("reads an older server's missing ended_at as the live or expired it can see", () => {
    expect(sessionOutcome({ expires_at: at(10) }, NOW).kind).toBe("live");
  });
});

describe("outcomeText", () => {
  it("names each outcome", () => {
    expect(outcomeText({ kind: "live" })).toBe("live");
    expect(outcomeText({ kind: "expired" })).toBe("expired");
    expect(outcomeText({ kind: "ended", at: at(-5) })).toMatch(/^ended early at /);
  });
});
