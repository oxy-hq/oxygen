// @vitest-environment jsdom

import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { FunctionPause, FunctionsAccess } from "@/types/appPauses";
import type { CustomApp } from "@/types/apps";
import { AppFunctionsState } from "./AppFunctionsState";
import { FunctionPauseAction } from "./FunctionPauseAction";

const setFunction = vi.fn();
const setApp = vi.fn();
let access: { data?: FunctionsAccess; isError: boolean; isPending: boolean };
let refusal: Error | null = null;

vi.mock("@/hooks/api/customApps/useFunctionPauses", () => ({
  useFunctionsAccess: () => access,
  useSetFunctionAccess: () => ({
    mutate: setFunction,
    isPending: false,
    error: refusal,
    reset: vi.fn()
  }),
  useSetFunctionsAccess: () => ({
    mutate: setApp,
    isPending: false,
    error: refusal,
    reset: vi.fn()
  })
}));

// Pinned: a body's `until` is the clock plus the duration, so the clock is the test's.
const NOW = Date.parse("2026-12-20T03:00:00Z");

const APP = { id: "app-1", name: "Bookkeeping", org_slug: "acme", slug: "books" } as CustomApp;

const held = (over: Partial<FunctionPause> = {}): FunctionPause => ({
  scope: "all",
  reason: "bad deploy",
  by: "ana@oxy.tech",
  at: "2026-12-20T02:00:00Z",
  until: null,
  ...over
});

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(NOW);
  access = {
    data: { paused: false, pause: null, functions: {} },
    isError: false,
    isPending: false
  };
  refusal = null;
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  setFunction.mockReset();
  setApp.mockReset();
});

const click = (id: string) => fireEvent.click(screen.getByTestId(id));
const type = (id: string, value: string) =>
  fireEvent.change(screen.getByTestId(id), { target: { value } });

describe("pausing one function", () => {
  const PAUSE = "admin-app-function-sync-pause";
  const action = (hasSchedule: boolean, pause?: FunctionPause) =>
    render(
      <FunctionPauseAction
        appId='app-1'
        name='sync'
        hasSchedule={hasSchedule}
        pause={pause}
        testId={PAUSE}
      />
    );

  it("writes nothing on the click that opens the dialog", () => {
    action(false);
    click(PAUSE);
    expect(screen.getByTestId(`${PAUSE}-dialog`)).toBeTruthy();
    expect(setFunction).not.toHaveBeenCalled();
  });

  it("needs a reason before the verb is enabled", () => {
    action(false);
    click(PAUSE);
    const ok = screen.getByTestId(`${PAUSE}-dialog-ok`) as HTMLButtonElement;
    expect(ok.disabled).toBe(true);
    type(`${PAUSE}-dialog-reason`, "   ");
    expect(ok.disabled).toBe(true);
    type(`${PAUSE}-dialog-reason`, "loops on retry");
    expect(ok.disabled).toBe(false);
  });

  it("names the consequence before the confirm", () => {
    action(false);
    click(PAUSE);
    expect(screen.getByTestId(`${PAUSE}-dialog-consequence`).textContent).toContain(
      "sync will be refused in every environment until resumed"
    );
  });

  it("sends the reason, until resumed, for everything", () => {
    action(false);
    click(PAUSE);
    type(`${PAUSE}-dialog-reason`, "  loops on retry ");
    click(`${PAUSE}-dialog-ok`);
    expect(setFunction).toHaveBeenCalledTimes(1);
    expect(setFunction.mock.calls[0]?.[0]).toEqual({
      name: "sync",
      body: { paused: true, scope: "all", reason: "loops on retry" }
    });
  });

  it("sends the chosen duration as until", () => {
    action(false);
    click(PAUSE);
    type(`${PAUSE}-dialog-reason`, "x");
    click(`${PAUSE}-dialog-duration-4h`);
    click(`${PAUSE}-dialog-ok`);
    expect(setFunction.mock.calls[0]?.[0].body).toEqual({
      paused: true,
      scope: "all",
      reason: "x",
      until: "2026-12-20T07:00:00.000Z"
    });
  });

  it("offers Everything or Schedule only to a function with a schedule, and sends the choice", () => {
    action(true);
    click(PAUSE);
    type(`${PAUSE}-dialog-reason`, "x");
    click(`${PAUSE}-dialog-scope-schedule`);
    expect(screen.getByTestId(`${PAUSE}-dialog-consequence`).textContent).toContain(
      "A person or a webhook can still run it"
    );
    click(`${PAUSE}-dialog-ok`);
    expect(setFunction.mock.calls[0]?.[0].body).toMatchObject({ paused: true, scope: "schedule" });
  });

  it("offers no scope to a function that has no schedule", () => {
    action(false);
    click(PAUSE);
    expect(screen.queryByTestId(`${PAUSE}-dialog-scope`)).toBeNull();
  });

  it("resumes with a confirm that names what starts again, and sends the bare switch", () => {
    action(true, held());
    expect(screen.getByTestId(PAUSE).textContent).toBe("Resume…");
    click(PAUSE);
    expect(screen.queryByTestId(`${PAUSE}-dialog-reason`)).toBeNull();
    expect(screen.getByTestId(`${PAUSE}-dialog-consequence`).textContent).toBe(
      "sync runs again, however it starts: a call, a schedule, a webhook or Run now."
    );
    click(`${PAUSE}-dialog-ok`);
    expect(setFunction.mock.calls[0]?.[0]).toEqual({ name: "sync", body: { paused: false } });
  });

  it("says why the server refused, inside the dialog", () => {
    refusal = new Error("too many pauses");
    action(false);
    click(PAUSE);
    expect(screen.getByTestId(`${PAUSE}-dialog-error`).textContent).toBe("too many pauses");
  });
});

describe("pausing only a schedule", () => {
  const PAUSE = "admin-app-schedule-sync-pause";
  const action = (pause?: FunctionPause) =>
    render(
      <FunctionPauseAction
        appId='app-1'
        name='sync'
        hasSchedule
        pause={pause}
        only='schedule'
        testId={PAUSE}
      />
    );

  it("always pauses the schedule alone, with no scope to choose", () => {
    action();
    expect(screen.getByTestId(PAUSE).textContent).toBe("Pause schedule…");
    click(PAUSE);
    expect(screen.queryByTestId(`${PAUSE}-dialog-scope`)).toBeNull();
    type(`${PAUSE}-dialog-reason`, "nightly is double-posting");
    click(`${PAUSE}-dialog-duration-1h`);
    click(`${PAUSE}-dialog-ok`);
    expect(setFunction.mock.calls[0]?.[0]).toEqual({
      name: "sync",
      body: {
        paused: true,
        scope: "schedule",
        reason: "nightly is double-posting",
        until: "2026-12-20T04:00:00.000Z"
      }
    });
  });

  it("resumes a schedule pause as the schedule", () => {
    action(held({ scope: "schedule" }));
    expect(screen.getByTestId(PAUSE).textContent).toBe("Resume schedule…");
    click(PAUSE);
    expect(screen.getByTestId(`${PAUSE}-dialog-consequence`).textContent).toBe(
      "sync's schedule fires again at its next time."
    );
  });

  it("has nothing to add when the whole function is paused", () => {
    action(held({ scope: "all" }));
    expect(screen.queryByTestId(PAUSE)).toBeNull();
  });
});

describe("the app's functions state", () => {
  const OK = "admin-app-functions-state-dialog-ok";

  it("reads running, read-only, with a Change… to open the dialog", () => {
    render(<AppFunctionsState app={APP} />);
    expect(screen.getByTestId("admin-app-functions-state").textContent).toBe("Functions running");
    expect(setApp).not.toHaveBeenCalled();
  });

  it("pauses with the reason optional: the bare switch when none is given", () => {
    render(<AppFunctionsState app={APP} />);
    click("admin-app-functions-state-change");
    expect(screen.getByTestId("admin-app-functions-state-dialog-consequence").textContent).toBe(
      "Every function of Bookkeeping will be refused in every environment until resumed. Its queued runs wait. Webhook senders get a 503 and retry."
    );
    expect((screen.getByTestId(OK) as HTMLButtonElement).disabled).toBe(false);
    click(OK);
    expect(setApp.mock.calls[0]?.[0]).toEqual({ paused: true });
  });

  it("pauses with a reason and a duration", () => {
    render(<AppFunctionsState app={APP} />);
    click("admin-app-functions-state-change");
    type("admin-app-functions-state-dialog-reason", "rotating the warehouse key");
    click("admin-app-functions-state-dialog-duration-24h");
    click(OK);
    expect(setApp.mock.calls[0]?.[0]).toEqual({
      paused: true,
      reason: "rotating the warehouse key",
      until: "2026-12-21T03:00:00.000Z"
    });
  });

  it("states who paused it, when, why and for how long", () => {
    access = {
      data: {
        paused: true,
        pause: held({ until: "2026-12-20T06:00:00Z", reason: "rotating key" }),
        functions: {}
      },
      isError: false,
      isPending: false
    };
    render(<AppFunctionsState app={APP} />);
    expect(screen.getByTestId("admin-app-functions-state").textContent).toBe("Functions paused");
    expect(screen.getByTestId("admin-app-functions-state").getAttribute("data-state")).toBe(
      "paused"
    );
    const note = screen.getByTestId("admin-app-functions-state-note").textContent ?? "";
    expect(note).toContain("ana@oxy.tech");
    expect(note).toContain("rotating key");
    expect(note).toContain("3h left");
  });

  it("is paused with no note when an older build or the runbook set it", () => {
    access = {
      data: { paused: true, pause: null, functions: {} },
      isError: false,
      isPending: false
    };
    render(<AppFunctionsState app={APP} />);
    expect(screen.getByTestId("admin-app-functions-state").textContent).toBe("Functions paused");
    expect(screen.queryByTestId("admin-app-functions-state-note")).toBeNull();
  });

  it("resumes with a confirm naming what starts again", () => {
    access = {
      data: { paused: true, pause: null, functions: {} },
      isError: false,
      isPending: false
    };
    render(<AppFunctionsState app={APP} />);
    click("admin-app-functions-state-change");
    expect(
      within(screen.getByTestId("admin-app-functions-state-dialog")).getByText(
        /runs again and its schedules fire/
      )
    ).toBeTruthy();
    click(OK);
    expect(setApp.mock.calls[0]?.[0]).toEqual({ paused: false });
  });

  it("resumes and drops the held runs when the discard box is ticked", () => {
    access = {
      data: { paused: true, pause: null, functions: {} },
      isError: false,
      isPending: false
    };
    render(<AppFunctionsState app={APP} />);
    click("admin-app-functions-state-change");
    click("admin-app-functions-state-dialog-discard");
    expect(screen.getByTestId(OK).textContent).toBe("Resume functions and discard");
    click(OK);
    expect(setApp.mock.calls[0]?.[0]).toEqual({ paused: false, discardQueued: true });
  });

  it("offers no discard on a pause", () => {
    render(<AppFunctionsState app={APP} />);
    click("admin-app-functions-state-change");
    expect(screen.queryByTestId("admin-app-functions-state-dialog-discard")).toBeNull();
  });

  it("counts the functions paused on their own, and drops one that has lapsed", () => {
    access = {
      data: {
        paused: false,
        pause: null,
        functions: {
          a: held({ scope: "schedule" }),
          b: held(),
          lapsed: held({ until: "2026-12-20T01:00:00Z" })
        }
      },
      isError: false,
      isPending: false
    };
    render(<AppFunctionsState app={APP} />);
    expect(screen.getByTestId("admin-app-functions-state-own").textContent).toBe(
      "2 functions paused on their own"
    );
  });

  // A read that failed is not "running": the line must not claim a state it never read.
  it("does not claim the functions are running when the state could not be read", () => {
    access = { data: undefined, isError: true, isPending: false };
    render(<AppFunctionsState app={APP} />);
    expect(screen.getByTestId("admin-app-functions-state").getAttribute("data-state")).toBe(
      "unknown"
    );
    expect(screen.getByTestId("admin-app-functions-state").textContent).not.toBe(
      "Functions running"
    );
  });
});
