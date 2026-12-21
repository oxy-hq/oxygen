// `ctx.tasks.hold / release / held` on the testing context: the hold lives in
// `state.tasks.hold`, a renewal keeps its `since`, a lapsed hold reads as none,
// and the host's argument checks hold, in its words.

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createTestContext } from "./context";
import { TASK_LIMITS } from "./host-contract";
import { HOST_ERROR_NAME } from "./host-error";

async function refusal(call: () => Promise<unknown>): Promise<Error> {
  try {
    await call();
  } catch (err) {
    return err as Error;
  }
  throw new Error("resolved instead of refusing");
}

const manifest = { slug: "ledger", functions: { guard: { route: true } } };
const NOW = Date.parse("2026-12-21T10:00:00Z");

beforeEach(() => {
  vi.useFakeTimers();
  vi.setSystemTime(NOW);
});
afterEach(() => vi.useRealTimers());

describe("ctx.tasks.hold", () => {
  it("holds, renews with its start kept, and releases", async () => {
    const t = createTestContext(manifest, { function: "guard" });
    expect(await t.ctx.tasks.held()).toEqual({ held: false });

    const first = await t.ctx.tasks.hold({ reason: "  daily budget spent  ", forSeconds: 21_600 });
    expect(first).toEqual({
      held: true,
      reason: "daily budget spent",
      since: "2026-12-21T10:00:00.000Z",
      until: "2026-12-21T16:00:00.000Z"
    });
    expect(t.state.tasks.hold).toEqual(first);

    vi.setSystemTime(NOW + 60_000);
    const renewed = await t.ctx.tasks.hold({ reason: "still spent" });
    expect(renewed).toEqual({
      held: true,
      reason: "still spent",
      since: "2026-12-21T10:00:00.000Z"
    });
    expect(await t.ctx.tasks.held()).toEqual(renewed);

    expect(await t.ctx.tasks.release()).toEqual({ released: true });
    expect(await t.ctx.tasks.release()).toEqual({ released: false });
    expect(t.state.tasks.hold).toBeNull();
    expect(t.calls.map((c) => c.op)).toEqual([
      "tasks.held",
      "tasks.hold",
      "tasks.hold",
      "tasks.held",
      "tasks.release",
      "tasks.release"
    ]);
  });

  it("reads a lapsed hold as none, and a new hold after it starts afresh", async () => {
    const t = createTestContext(manifest, { function: "guard" });
    await t.ctx.tasks.hold({ forSeconds: 60 });
    vi.setSystemTime(NOW + 61_000);
    expect(await t.ctx.tasks.held()).toEqual({ held: false });
    const again = await t.ctx.tasks.hold();
    expect(again).toEqual({ held: true, reason: "", since: "2026-12-21T10:01:01.000Z" });
  });

  it("refuses arguments out of range, in the host's words", async () => {
    const t = createTestContext(manifest, { function: "guard" });
    const long = await refusal(() =>
      t.ctx.tasks.hold({ reason: "x".repeat(TASK_LIMITS.holdReasonChars + 1) })
    );
    expect(long.name).toBe(HOST_ERROR_NAME);
    expect(long.message).toContain(
      `TaskBadRequest: \`reason\` is ${TASK_LIMITS.holdReasonChars + 1} characters; the limit is ${TASK_LIMITS.holdReasonChars}`
    );
    for (const forSeconds of [59, 604_801, 1.5]) {
      const err = await refusal(() => t.ctx.tasks.hold({ forSeconds }));
      expect(err.message).toContain(
        "`forSeconds` must be a whole number from 60 to 604800 (a minute to a week)"
      );
    }
    expect(t.state.tasks.hold).toBeNull();
  });

  it("lets a test place a hold for a function to read", async () => {
    const t = createTestContext(manifest, { function: "guard" });
    t.state.tasks.hold = { held: true, reason: "admin", since: "2026-12-21T09:00:00.000Z" };
    expect(await t.ctx.tasks.held()).toMatchObject({ held: true, reason: "admin" });
  });
});
