import { describe, expect, it } from "vitest";
import { createTestContext } from "./context";
import { functionTimeoutMs } from "./sleep";

const manifest = {
  slug: "sleepy",
  functions: {
    route: {},
    slow: { timeoutSeconds: 2 },
    pull: { pipelineSource: true }
  }
};

describe("ctx.sleep in the testing context", () => {
  it("waits for real by default and records the wait", async () => {
    const t = createTestContext(manifest, { function: "route" });
    const started = Date.now();
    await t.ctx.sleep(30);
    expect(Date.now() - started).toBeGreaterThanOrEqual(25);
    expect(t.state.sleeps).toEqual([30]);
  });

  it("hands a granted wait to the `sleep` option instead, when given", async () => {
    const asked: number[] = [];
    const t = createTestContext(manifest, {
      function: "route",
      sleep: async (ms) => {
        asked.push(ms);
      }
    });
    await t.ctx.sleep(5000);
    await t.ctx.sleep(0);
    expect(asked).toEqual([5000, 0]);
    expect(t.state.sleeps).toEqual([5000, 0]);
  });

  it("refuses what the host refuses, in the host's words", async () => {
    const t = createTestContext(manifest, { function: "slow", sleep: async () => {} });
    await expect(t.ctx.sleep(2001)).rejects.toThrow(
      "ctx.sleep: 2001 ms is longer than the function's timeout of 2000 ms"
    );
    for (const bad of [Number.NaN, -1, Number.POSITIVE_INFINITY, "5", undefined]) {
      await expect(t.ctx.sleep(bad as number)).rejects.toThrow(TypeError);
    }
    await expect(t.ctx.sleep(-1)).rejects.toThrow(
      "ctx.sleep: ms must be a finite number of milliseconds, 0 or more (got -1)"
    );
    expect(t.state.sleeps).toEqual([]);
  });

  it("caps a wait at the function's timeout as the server resolves it", () => {
    expect(functionTimeoutMs(manifest, "route")).toBe(10_000);
    expect(functionTimeoutMs(manifest, "slow")).toBe(2_000);
    expect(functionTimeoutMs(manifest, "pull")).toBe(300_000);
    expect(functionTimeoutMs({ functions: { x: { timeoutSeconds: 900 } } }, "x")).toBe(300_000);
  });
});
