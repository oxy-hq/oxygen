import { describe, expect, it } from "vitest";
import {
  type DiagnosisState,
  failureOf,
  MAX_MINUTES,
  offNotice,
  parseMinutes,
  podLine,
  stateCopy,
  timeLeft,
  untilText,
  whereLogsGo
} from "./diagnosisModel";

const STATES: DiagnosisState[] = [
  "on",
  "off",
  "idle",
  "unsupported",
  "forbidden",
  "rejected",
  "unavailable",
  "unreachable",
  "failed",
  "no_pods"
];

describe("the words for each state", () => {
  it("every state has its own sentence", () => {
    const texts = STATES.map((s) => stateCopy(s).text);
    expect(new Set(texts).size).toBe(STATES.length);
  });

  it("an engine that cannot do this says so and is not an error", () => {
    const c = stateCopy("unsupported");
    expect(c.text).toBe("This engine version cannot do this.");
    expect(c.tone).not.toBe("problem");
  });

  it("an idle tenant is told to run a query, and is not an error", () => {
    const c = stateCopy("idle");
    expect(c.text).toContain("idle");
    expect(c.text).toContain("Run a query first");
    expect(c.tone).toBe("quiet");
  });

  it("a missing token names the variable to set, and a rejected one says both sides must match", () => {
    expect(stateCopy("forbidden").text).toContain("AIRHOUSE_MONITORING_TOKEN");
    expect(stateCopy("rejected").text).toContain("same value");
  });

  it("503 and an unreachable pod are problems, each in its own words", () => {
    expect(stateCopy("unavailable")).toMatchObject({ tone: "problem" });
    expect(stateCopy("unavailable").text).toContain("503");
    expect(stateCopy("unreachable")).toMatchObject({ tone: "problem", text: "No pod answered." });
  });

  it("only on is a working state", () => {
    expect(STATES.filter((s) => stateCopy(s).tone === "ok")).toEqual(["on"]);
  });
});

describe("where the logs go, in one line", () => {
  it("names the target and says they are read in the log pipeline", () => {
    const line = whereLogsGo("airhouse::diagnostics");
    expect(line).toContain("airhouse::diagnostics");
    expect(line).toContain("log pipeline");
    expect(line).not.toContain("\n");
  });
});

describe("time left", () => {
  it("is seconds under a minute and rounds minutes up, so it never reads 0 min while on", () => {
    expect(timeLeft(45)).toBe("45 s left");
    expect(timeLeft(0)).toBe("0 s left");
    expect(timeLeft(60)).toBe("1 min left");
    expect(timeLeft(61)).toBe("2 min left");
    expect(timeLeft(212)).toBe("4 min left");
  });

  it("the until text has the time and what is left, or whichever the server sent", () => {
    expect(untilText({ until: "2026-12-21T09:15:00Z", remaining_seconds: 212 })).toBe(
      "until 09:15:00 UTC, 4 min left"
    );
    expect(untilText({ until: "2026-12-21T09:15:00Z" })).toBe("until 09:15:00 UTC");
    expect(untilText({ remaining_seconds: 30 })).toBe("30 s left");
    expect(untilText({})).toBeNull();
  });
});

describe("the minutes field", () => {
  it("empty is the default of 5", () => {
    expect(parseMinutes("")).toEqual({ ok: true, minutes: 5 });
    expect(parseMinutes("  ")).toEqual({ ok: true, minutes: 5 });
  });

  it("takes 1 to the most, both ends included", () => {
    expect(parseMinutes("1")).toEqual({ ok: true, minutes: 1 });
    expect(parseMinutes(String(MAX_MINUTES))).toEqual({ ok: true, minutes: 30 });
    expect(parseMinutes(" 12 ")).toEqual({ ok: true, minutes: 12 });
  });

  it("refuses 0, one past the most, and what is not a whole number", () => {
    expect(parseMinutes("0")).toEqual({ ok: false, error: "From 1 to 30 minutes." });
    expect(parseMinutes("31")).toEqual({ ok: false, error: "From 1 to 30 minutes." });
    for (const t of ["-5", "1.5", "5m", "abc", "1e1"]) {
      expect(parseMinutes(t), t).toEqual({ ok: false, error: "Whole minutes only." });
    }
  });

  it("uses the engine's most when it says a lower one", () => {
    expect(parseMinutes("11", 10)).toEqual({ ok: false, error: "From 1 to 10 minutes." });
    expect(parseMinutes("10", 10)).toEqual({ ok: true, minutes: 10 });
  });
});

describe("the pod line and the failure of the request itself", () => {
  it("names each pod and what it said", () => {
    expect(
      podLine([
        { pod: "dp-0", pod_address: "a", outcome: "on" },
        { pod: "dp-1", pod_address: "b", outcome: "idle" }
      ])
    ).toBe("dp-0 on, dp-1 idle");
  });

  it("each status of Oxy's own preconditions is its own failure", () => {
    expect(failureOf(404)).toBe("no-tenant");
    expect(failureOf(409)).toBe("removing");
    expect(failureOf(503)).toBe("not-configured");
    expect(failureOf(400)).toBe("invalid");
    expect(failureOf(500)).toBe("other");
    expect(failureOf(undefined)).toBe("other");
  });
});

describe("offNotice", () => {
  it.each(["off", "idle"] as const)("%s after turning off is a success", (state) => {
    expect(offNotice(state)).toEqual({ ok: true });
  });

  it.each([
    "on",
    "unsupported",
    "forbidden",
    "rejected",
    "unavailable",
    "unreachable",
    "failed",
    "no_pods"
  ] as const)("%s is told in the state's own words", (state) => {
    expect(offNotice(state)).toEqual({ ok: false, text: stateCopy(state).text });
  });
});
