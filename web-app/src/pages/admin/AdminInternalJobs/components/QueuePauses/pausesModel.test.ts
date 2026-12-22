import { AxiosError, type AxiosResponse } from "axios";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  consequence,
  heldLabel,
  heldOrgs,
  isPausesHidden,
  liftsIn,
  PAUSE_DEFAULTS,
  type PauseFormValues,
  pauseTitle,
  resumeCaveat,
  toPauseBody,
  validatePause
} from "./pausesModel";

const NOW = Date.parse("2026-12-19T10:00:00Z");

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(NOW);
});
afterEach(() => vi.useRealTimers());

const form = (over: Partial<PauseFormValues>): PauseFormValues => ({
  ...PAUSE_DEFAULTS,
  reason: "rollout",
  ...over
});

const WS = "7f9c8d6b-5a11-4c2e-9d3f-0a1b2c3d4e5f";

describe("pauseTitle", () => {
  it("names an app's hold by the app and its environment", () => {
    expect(pauseTitle({ scope: "app", target: `${WS}/production`, target_label: "Kept" })).toBe(
      "App: Kept · production"
    );
    expect(pauseTitle({ scope: "app", target: `${WS}/dev-tay`, target_label: null })).toBe(
      `App: ${WS} · dev-tay`
    );
  });

  it("names a function pause by the app, the function and a cron-only scope", () => {
    expect(pauseTitle({ scope: "app_function", target: `${WS}/drain`, target_label: "Kept" })).toBe(
      "Function: Kept · drain"
    );
    expect(
      pauseTitle({ scope: "app_function_schedule", target: `${WS}/drain`, target_label: null })
    ).toBe(`Function: ${WS} · drain (cron fires)`);
  });

  it("names an app pause by the app, and an org pause by the org and the app", () => {
    expect(pauseTitle({ scope: "app_functions_paused", target: WS, target_label: "Kept" })).toBe(
      "App paused: Kept"
    );
    expect(
      pauseTitle({
        scope: "org_functions_paused",
        target: WS,
        target_label: "Kept",
        org_id: "o1",
        org_label: "Acme"
      })
    ).toBe("Org paused: Acme · Kept");
  });

  it("groups the org switch's rows by org, with their held runs", () => {
    const row = (org_id: string | null, held_runs: number, scope = "org_functions_paused") =>
      ({ scope, org_id, org_label: org_id === "o2" ? "Beta" : "Acme", held_runs }) as const;
    expect(
      heldOrgs([
        row("o1", 2),
        row("o1", 1),
        row("o2", 0),
        row("o1", 5, "app_functions_paused"),
        row(null, 4)
      ] as Parameters<typeof heldOrgs>[0])
    ).toEqual([
      { orgId: "o1", label: "Acme", apps: 2, heldRuns: 3 },
      { orgId: "o2", label: "Beta", apps: 1, heldRuns: 0 }
    ]);
  });

  it("warns that resuming a function pause here lifts only the queue's hold", () => {
    expect(resumeCaveat({ scope: "app_function" })).toMatch(/queue's hold only/);
    expect(resumeCaveat({ scope: "app_function_schedule" })).toMatch(/app's console/);
    expect(resumeCaveat({ scope: "app" })).toBeNull();
    expect(resumeCaveat({ scope: "workspace" })).toBeNull();
  });

  it("names what is paused", () => {
    expect(pauseTitle({ scope: "all", target: "", target_label: null })).toBe("Everything");
    expect(pauseTitle({ scope: "source_type", target: "airway", target_label: null })).toBe(
      "Kind: airway"
    );
    expect(pauseTitle({ scope: "workspace", target: WS, target_label: "Acme" })).toBe(
      "Workspace: Acme"
    );
    expect(pauseTitle({ scope: "workspace", target: WS, target_label: null })).toBe(
      `Workspace: ${WS}`
    );
  });
});

describe("liftsIn", () => {
  const at = (secs: number) => new Date(NOW + secs * 1000).toISOString();

  it("says until resumed for a pause with no end", () => {
    expect(liftsIn(null, Date.now())).toBe("until resumed");
  });

  it("counts down in whole minutes, rounding up", () => {
    expect(liftsIn(at(42 * 60), Date.now())).toBe("lifts in 42 min");
    expect(liftsIn(at(42 * 60 - 20), Date.now())).toBe("lifts in 42 min");
    expect(liftsIn(at(3 * 3600 + 5 * 60), Date.now())).toBe("lifts in 3 h 5 min");
    expect(liftsIn(at(30), Date.now())).toBe("lifts in under a minute");
  });

  it("reads a lapsed pause as lifting now, and uses the pinned clock by default", () => {
    expect(liftsIn(at(-5))).toBe("lifting now");
    expect(liftsIn(at(600))).toBe("lifts in 10 min");
  });
});

describe("heldLabel", () => {
  it("counts the runs waiting", () => {
    expect(heldLabel(0)).toBe("no runs waiting");
    expect(heldLabel(1)).toBe("1 run waiting");
    expect(heldLabel(12)).toBe("12 runs waiting");
    expect(heldLabel(1500)).toBe("1,500 runs waiting");
  });
});

describe("isPausesHidden", () => {
  const err = (status: number) =>
    new AxiosError("x", "ERR_BAD_REQUEST", undefined, undefined, { status } as AxiosResponse);

  it("hides the control on 404 only", () => {
    expect(isPausesHidden(err(404))).toBe(true);
    expect(isPausesHidden(err(500))).toBe(false);
    expect(isPausesHidden(err(403))).toBe(false);
    expect(isPausesHidden(new Error("404"))).toBe(false);
  });
});

describe("validatePause", () => {
  it("accepts an all-scope pause with a reason", () => {
    expect(validatePause(form({}))).toEqual({});
  });

  it("requires a reason of at least 3 characters, ignoring padding", () => {
    expect(validatePause(form({ reason: "  ab " })).reason).toBe(
      "Give a reason of at least 3 characters."
    );
    expect(validatePause(form({ reason: "abc" }))).toEqual({});
  });

  it("requires a kind for a kind pause", () => {
    expect(validatePause(form({ scope: "source_type", target: " " })).target).toBe(
      "Name the kind of work."
    );
    expect(validatePause(form({ scope: "source_type", target: "airway" }))).toEqual({});
  });

  it("requires a UUID for a workspace pause", () => {
    expect(validatePause(form({ scope: "workspace", target: "" })).target).toBe(
      "Enter the workspace id."
    );
    expect(validatePause(form({ scope: "workspace", target: "acme" })).target).toBe(
      "A workspace id is a UUID."
    );
    expect(validatePause(form({ scope: "workspace", target: WS }))).toEqual({});
  });

  it("does not ask the all scope for a target", () => {
    expect(validatePause(form({ scope: "all", target: "" })).target).toBeUndefined();
  });
});

describe("toPauseBody", () => {
  it("omits the target for all and the expiry for until-resumed", () => {
    expect(toPauseBody(form({ scope: "all", target: "ignored", duration: "until" }))).toEqual({
      scope: "all",
      reason: "rollout"
    });
  });

  it("maps each duration to seconds and trims the target and reason", () => {
    expect(
      toPauseBody(
        form({ scope: "source_type", target: " airway ", reason: " rollout ", duration: "15m" })
      )
    ).toEqual({ scope: "source_type", target: "airway", reason: "rollout", expires_in_secs: 900 });
    expect(toPauseBody(form({ duration: "1h" })).expires_in_secs).toBe(3600);
    expect(toPauseBody(form({ duration: "4h" })).expires_in_secs).toBe(14400);
  });
});

describe("consequence", () => {
  it("states what stops starting and what does not", () => {
    expect(consequence({ scope: "source_type", target: "airway" })).toBe(
      "New runs of airway stop starting until this is lifted. Runs already in progress finish. Scheduled work still queues and starts when you resume."
    );
    expect(consequence({ scope: "all", target: "" })).toContain("New runs of everything");
    expect(consequence({ scope: "workspace", target: ` ${WS} ` })).toContain(
      `New runs of workspace ${WS} stop`
    );
  });
});
