import { describe, expect, it } from "vitest";
import type { FunctionPause, FunctionsAccess } from "@/types/appPauses";
import {
  appPauseBody,
  appResumeBody,
  functionPauseBody,
  functionResumeBody,
  heldFunctions,
  holds,
  pauseCopy,
  REASON_MAX,
  reasonProblem,
  remaining,
  untilFor
} from "./pauses";

// Every test names its clock: a body built from "now" is a fixture of the clock.
const NOW = Date.parse("2026-12-20T03:00:00Z");

const pause = (over: Partial<FunctionPause> = {}): FunctionPause => ({
  scope: "all",
  reason: "bad deploy",
  by: "ana@oxy.tech",
  at: "2026-12-20T02:00:00Z",
  until: null,
  ...over
});

describe("untilFor", () => {
  it("is null for 'until resumed' and the instant otherwise", () => {
    expect(untilFor("until-resumed", NOW)).toBeNull();
    expect(untilFor("1h", NOW)).toBe("2026-12-20T04:00:00.000Z");
    expect(untilFor("4h", NOW)).toBe("2026-12-20T07:00:00.000Z");
    expect(untilFor("24h", NOW)).toBe("2026-12-21T03:00:00.000Z");
  });
});

describe("the app pause request", () => {
  it("sends only what was chosen: the bare switch when nothing was", () => {
    expect(appPauseBody({ reason: "  ", duration: "until-resumed", scope: "all" }, NOW)).toEqual({
      paused: true
    });
  });

  it("carries a trimmed reason and the duration as until", () => {
    expect(
      appPauseBody({ reason: " rotating the key ", duration: "4h", scope: "all" }, NOW)
    ).toEqual({ paused: true, reason: "rotating the key", until: "2026-12-20T07:00:00.000Z" });
  });

  it("resumes with the bare switch", () => {
    expect(appResumeBody()).toEqual({ paused: false });
  });

  it("asks for the held runs to be dropped only when told to", () => {
    expect(appResumeBody(false)).toEqual({ paused: false });
    expect(appResumeBody(true)).toEqual({ paused: false, discardQueued: true });
  });
});

describe("the function pause request", () => {
  it("always names the scope and the reason", () => {
    expect(
      functionPauseBody({ reason: "loops on retry", duration: "until-resumed", scope: "all" }, NOW)
    ).toEqual({ paused: true, scope: "all", reason: "loops on retry" });
  });

  it("holds only the schedule when asked, for a time", () => {
    expect(functionPauseBody({ reason: "x", duration: "1h", scope: "schedule" }, NOW)).toEqual({
      paused: true,
      scope: "schedule",
      reason: "x",
      until: "2026-12-20T04:00:00.000Z"
    });
  });

  it("resumes with the bare switch", () => {
    expect(functionResumeBody()).toEqual({ paused: false });
  });
});

describe("reasonProblem", () => {
  it("makes a function's reason mandatory and the app's optional", () => {
    expect(reasonProblem("   ", true)).toBe("A reason is required.");
    expect(reasonProblem("   ", false)).toBeNull();
    expect(reasonProblem("ok", true)).toBeNull();
  });

  it("refuses what the server would: past 500 characters after trimming", () => {
    expect(reasonProblem("x".repeat(REASON_MAX), true)).toBeNull();
    expect(reasonProblem(`${"x".repeat(REASON_MAX)}y`, true)).toMatch(/500/);
    expect(reasonProblem(` ${"x".repeat(REASON_MAX)} `, true)).toBeNull();
  });
});

describe("expiry", () => {
  it("holds with no until, and until the instant", () => {
    expect(holds(pause({ until: null }), NOW)).toBe(true);
    expect(holds(pause({ until: "2026-12-20T03:00:01Z" }), NOW)).toBe(true);
    expect(holds(pause({ until: "2026-12-20T03:00:00Z" }), NOW)).toBe(false);
    expect(holds(pause({ until: "2026-12-20T02:59:00Z" }), NOW)).toBe(false);
  });

  it("says what is left, in the unit that reads", () => {
    expect(remaining(null, NOW)).toBe("until resumed");
    expect(remaining("2026-12-20T03:00:30Z", NOW)).toBe("1m left");
    expect(remaining("2026-12-20T03:42:00Z", NOW)).toBe("42m left");
    expect(remaining("2026-12-20T06:20:00Z", NOW)).toBe("3h 20m left");
    expect(remaining("2026-12-20T07:00:00Z", NOW)).toBe("4h left");
    expect(remaining("2026-12-22T09:00:00Z", NOW)).toBe("2d left");
    expect(remaining("2026-12-20T02:00:00Z", NOW)).toBe("ended");
  });
});

describe("heldFunctions", () => {
  const access: FunctionsAccess = {
    paused: false,
    pause: null,
    functions: {
      zeta: pause(),
      alpha: pause({ scope: "schedule" }),
      lapsed: pause({ until: "2026-12-20T01:00:00Z" })
    }
  };

  it("lists the pauses that still hold, by name, and drops a lapsed one", () => {
    expect(heldFunctions(access, NOW).map(([name]) => name)).toEqual(["alpha", "zeta"]);
  });

  it("is empty before the state is read", () => {
    expect(heldFunctions(undefined, NOW)).toEqual([]);
  });
});

describe("pauseCopy", () => {
  const app = { kind: "app", appName: "Bookkeeping" } as const;

  it("names the app and the 503 before the app confirm", () => {
    const copy = pauseCopy(app, true, "until-resumed");
    expect(copy.consequence).toBe(
      "Every function of Bookkeeping will be refused in every environment until resumed. Its queued runs wait. Webhook senders get a 503 and retry."
    );
    expect(copy.confirm).toBe("Pause functions");
  });

  it("says a timed pause ends by itself", () => {
    expect(pauseCopy(app, true, "4h").consequence).toContain("for 4 hours, then run again");
  });

  it("says what starts again on a resume, and that a function's own pause stays", () => {
    const copy = pauseCopy(app, false, "until-resumed");
    expect(copy.consequence).toContain("runs again and its schedules fire");
    expect(copy.consequence).toContain("stays paused");
  });

  it("tells a schedule pause from a function pause", () => {
    const schedule = pauseCopy({ kind: "function", name: "sync", scope: "schedule" }, true, "1h");
    expect(schedule.consequence).toBe(
      "sync's schedule stops firing in every environment for 1 hour. A person or a webhook can still run it."
    );
    const whole = pauseCopy(
      { kind: "function", name: "sync", scope: "all" },
      true,
      "until-resumed"
    );
    expect(whole.consequence).toContain("however it starts");
    expect(whole.consequence).not.toContain("A person or a webhook can still run it");
  });

  it("names what a function resume restarts", () => {
    expect(
      pauseCopy({ kind: "function", name: "sync", scope: "schedule" }, false, "1h").confirm
    ).toBe("Resume schedule");
    expect(
      pauseCopy({ kind: "function", name: "sync", scope: "all" }, false, "1h").consequence
    ).toContain("runs again");
  });
});
