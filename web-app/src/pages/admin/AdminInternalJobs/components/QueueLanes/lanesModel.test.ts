import { describe, expect, it } from "vitest";
import {
  inFlightLabel,
  kindsLabel,
  laneFormDefaults,
  laneState,
  limitConsequence,
  parseLimitInput,
  perWorkspaceLabel,
  toLaneBody,
  validateLaneForm
} from "./lanesModel";

const lane = (over: Partial<Parameters<typeof laneState>[0]> = {}) => ({
  in_flight: 3,
  waiting: 0,
  max_in_flight: null,
  max_in_flight_per_workspace: null,
  ...over
});

describe("laneState", () => {
  it("is unlimited with no limit at all", () => {
    expect(laneState(lane({ waiting: 50 }))).toBe("unlimited");
  });

  it("is open with room under the limit", () => {
    expect(laneState(lane({ max_in_flight: 12, waiting: 5 }))).toBe("open");
  });

  it("is open exactly at the limit when nothing waits", () => {
    expect(laneState(lane({ in_flight: 12, max_in_flight: 12, waiting: 0 }))).toBe("open");
  });

  it("is full exactly at the limit with runs waiting", () => {
    expect(laneState(lane({ in_flight: 12, max_in_flight: 12, waiting: 1 }))).toBe("full");
  });

  it("is full when over the limit with runs waiting", () => {
    expect(laneState(lane({ in_flight: 15, max_in_flight: 12, waiting: 2 }))).toBe("full");
  });

  it("is closed at limit 0, whatever waits", () => {
    expect(laneState(lane({ in_flight: 0, max_in_flight: 0, waiting: 0 }))).toBe("closed");
    expect(laneState(lane({ in_flight: 2, max_in_flight: 0, waiting: 9 }))).toBe("closed");
  });

  it("is open, not unlimited, with only a per-workspace limit", () => {
    expect(laneState(lane({ max_in_flight_per_workspace: 4, waiting: 9 }))).toBe("open");
  });
});

describe("inFlightLabel", () => {
  it("shows the count alone with no limit, and against the limit with one", () => {
    expect(inFlightLabel({ in_flight: 3, max_in_flight: null })).toBe("3");
    expect(inFlightLabel({ in_flight: 3, max_in_flight: 12 })).toBe("3 / 12");
    expect(inFlightLabel({ in_flight: 0, max_in_flight: 0 })).toBe("0 / 0");
  });
});

describe("kindsLabel", () => {
  it("says everything else for the default lane", () => {
    expect(kindsLabel({ lane: "default", kinds: [] })).toBe("everything else");
  });

  it("lists the kinds of any other lane", () => {
    expect(kindsLabel({ lane: "heavy", kinds: ["airway", "workflow"] })).toBe("airway, workflow");
    expect(kindsLabel({ lane: "sandbox", kinds: [] })).toBe("");
  });
});

describe("perWorkspaceLabel", () => {
  it("is the limit or a dash", () => {
    expect(perWorkspaceLabel({ max_in_flight_per_workspace: 4 })).toBe("4");
    expect(perWorkspaceLabel({ max_in_flight_per_workspace: null })).toBe("—");
  });
});

describe("limitConsequence", () => {
  const sandbox = { lane: "sandbox", waiting: 9 };

  it("states both limits and what the queue does", () => {
    expect(limitConsequence(sandbox, { max_in_flight: 12, max_in_flight_per_workspace: 4 })).toBe(
      "At most 12 sandbox runs in flight, 4 per workspace. 9 waiting runs stay queued until a place frees."
    );
  });

  it("handles a fleet-wide limit alone, singular nouns and an empty queue", () => {
    expect(
      limitConsequence(
        { lane: "sandbox", waiting: 1 },
        { max_in_flight: 1, max_in_flight_per_workspace: null }
      )
    ).toBe("At most 1 sandbox run in flight. 1 waiting run stays queued until a place frees.");
    expect(
      limitConsequence(
        { lane: "sandbox", waiting: 0 },
        { max_in_flight: 5, max_in_flight_per_workspace: null }
      )
    ).toBe("At most 5 sandbox runs in flight.");
  });

  it("handles a per-workspace limit alone", () => {
    expect(limitConsequence(sandbox, { max_in_flight: null, max_in_flight_per_workspace: 4 })).toBe(
      "At most 4 sandbox runs in flight per workspace. 9 waiting runs stay queued until a place frees."
    );
  });

  it("states lifting, and that waiting runs can start", () => {
    expect(
      limitConsequence(sandbox, { max_in_flight: null, max_in_flight_per_workspace: null })
    ).toBe("No limit on sandbox. 9 waiting runs can start.");
    expect(
      limitConsequence(
        { lane: "sandbox", waiting: 1 },
        { max_in_flight: null, max_in_flight_per_workspace: null }
      )
    ).toBe("No limit on sandbox. 1 waiting run can start.");
    expect(
      limitConsequence(
        { lane: "sandbox", waiting: 0 },
        { max_in_flight: null, max_in_flight_per_workspace: null }
      )
    ).toBe("No limit on sandbox.");
  });

  it("states closing", () => {
    expect(limitConsequence(sandbox, { max_in_flight: 0, max_in_flight_per_workspace: null })).toBe(
      "sandbox is closed: no run starts until this changes. Runs already going finish. 9 waiting runs stay queued."
    );
  });
});

describe("parseLimitInput", () => {
  it("reads empty as no limit and digits as a number", () => {
    expect(parseLimitInput("")).toBeNull();
    expect(parseLimitInput("   ")).toBeNull();
    expect(parseLimitInput("0")).toBe(0);
    expect(parseLimitInput(" 12 ")).toBe(12);
  });

  it("refuses anything that is not a whole number", () => {
    expect(parseLimitInput("-1")).toBe("invalid");
    expect(parseLimitInput("1.5")).toBe("invalid");
    expect(parseLimitInput("12a")).toBe("invalid");
    expect(parseLimitInput("1e3")).toBe("invalid");
  });
});

describe("validateLaneForm", () => {
  const ok = { maxInFlight: "12", perWorkspace: "4", reason: "protect the box" };

  it("accepts a valid form, a lift, and a closed lane", () => {
    expect(validateLaneForm(ok)).toEqual({});
    expect(validateLaneForm({ ...ok, maxInFlight: "", perWorkspace: "" })).toEqual({});
    expect(validateLaneForm({ ...ok, maxInFlight: "0" })).toEqual({});
  });

  it("refuses a per-workspace 0, out-of-range and non-numeric limits", () => {
    expect(validateLaneForm({ ...ok, perWorkspace: "0" }).perWorkspace).toBeDefined();
    expect(validateLaneForm({ ...ok, maxInFlight: "100001" }).maxInFlight).toBeDefined();
    expect(validateLaneForm({ ...ok, maxInFlight: "abc" }).maxInFlight).toBeDefined();
    expect(validateLaneForm({ ...ok, maxInFlight: "100000" })).toEqual({});
  });

  it("requires a reason of 3 to 500 characters, even when lifting", () => {
    const lift = { ...ok, maxInFlight: "", perWorkspace: "" };
    expect(validateLaneForm({ ...lift, reason: "  a " }).reason).toBeDefined();
    expect(validateLaneForm({ ...lift, reason: "x".repeat(501) }).reason).toBeDefined();
    expect(validateLaneForm({ ...lift, reason: "x".repeat(500) })).toEqual({});
  });
});

describe("toLaneBody and laneFormDefaults", () => {
  it("sends both limits and a trimmed reason", () => {
    expect(toLaneBody({ maxInFlight: "0", perWorkspace: "", reason: " incident " })).toEqual({
      max_in_flight: 0,
      max_in_flight_per_workspace: null,
      reason: "incident"
    });
  });

  it("starts from the lane's current limits with no reason", () => {
    expect(laneFormDefaults({ max_in_flight: 12, max_in_flight_per_workspace: null })).toEqual({
      maxInFlight: "12",
      perWorkspace: "",
      reason: ""
    });
  });
});
