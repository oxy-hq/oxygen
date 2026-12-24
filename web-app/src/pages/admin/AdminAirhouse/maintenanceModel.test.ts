import { describe, expect, it } from "vitest";
import { failureOf, formatTime, MAX_REASON_CHARS, parsePause } from "./maintenanceModel";

const now = new Date("2030-01-01T00:00:00Z").getTime();

describe("parsePause", () => {
  it("has nothing to send without a reason, or with one too long", () => {
    expect(parsePause({ reason: "  ", until: "" }, now).change).toBeNull();
    const long = "é".repeat(MAX_REASON_CHARS);
    expect(parsePause({ reason: long, until: "" }, now).change).not.toBeNull();
    expect(parsePause({ reason: `${long}é`, until: "" }, now).change).toBeNull();
  });

  it("refuses an end that is not after now", () => {
    const at = parsePause({ reason: "r", until: "2030-01-01T00:00:00Z" }, now);
    expect(at.change).toBeNull();
    expect(at.untilError).not.toBeNull();
    const later = parsePause({ reason: "r", until: "2030-01-01T00:01:00Z" }, now);
    expect(later.change).toEqual({
      paused: true,
      reason: "r",
      paused_until: "2030-01-01T00:01:00.000Z"
    });
  });
});

describe("formatTime", () => {
  it("shows UTC to the minute, and leaves other text alone", () => {
    expect(formatTime("2026-12-23T09:30:45.5+07:00")).toBe("2026-12-23 02:30 UTC");
    expect(formatTime("soon")).toBe("soon");
  });
});

describe("failureOf", () => {
  it("tells a build without the route from any other failure", () => {
    expect(failureOf(501)).toBe("no-route");
    for (const status of [404, 409, 502, 503, undefined]) expect(failureOf(status)).toBe("other");
  });
});
