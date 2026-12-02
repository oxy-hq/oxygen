// The test context's `ctx.math` (`./math`), as `context.test.ts` tests the rest.

import { describe, expect, it } from "vitest";
import type { DecisionRun } from "../decision";
import { createTestContext } from "./context";
import { REFUSALS } from "./host-contract";
import { HOST_ERROR_NAME } from "./host-error";

/** A function the manifest grants nothing, so every `ctx.math` op is refused. */
const echo = () =>
  createTestContext(
    { slug: "platform-canary", functions: { echo: { route: true } } },
    {
      function: "echo"
    }
  );

async function refusal(call: () => Promise<unknown>): Promise<Error> {
  try {
    await call();
  } catch (err) {
    return err as Error;
  }
  throw new Error("resolved instead of refusing");
}

describe("ctx.math", () => {
  const decider = () =>
    createTestContext(
      { slug: "restock", functions: { f: { decisions: { enabled: true } } } },
      { function: "f" }
    );

  it("refuses every ctx.math op without decisions.enabled, in the host's words", async () => {
    const t = echo();
    const calls = [
      () => t.ctx.math.simulate("fbm", { mode: "evaluate", candidates: [{ cover: 7 }] }),
      () => t.ctx.math.optimize("fbm"),
      () => t.ctx.math.run("run-1")
    ];
    for (const call of calls) {
      const err = await refusal(call);
      expect(err.name).toBe(HOST_ERROR_NAME);
      expect(err.message).toBe(`ctx.math: ${REFUSALS.decisions.refusal}`);
    }
    expect(t.calls.map((c) => [c.op, c.outcome])).toEqual([
      ["math.simulate", "refused"],
      ["math.optimize", "refused"],
      ["math.run", "refused"]
    ]);
  });

  it("records each start with its options and hands back a run id", async () => {
    const t = decider();
    const { runId } = await t.ctx.math.simulate("fbm", {
      mode: "evaluate",
      candidates: [{ cover: 7 }, { cover: 9 }],
      budgets: { wall_seconds: 60 }
    });
    const optimized = await t.ctx.math.optimize("fbm", { detail: true });
    expect(runId).not.toBe(optimized.runId);
    expect(t.calls).toMatchObject([
      {
        op: "math.simulate",
        args: {
          name: "fbm",
          mode: "evaluate",
          candidates: [{ cover: 7 }, { cover: 9 }],
          budgets: { wall_seconds: 60 }
        },
        outcome: "ok",
        result: { runId }
      },
      { op: "math.optimize", args: { name: "fbm", detail: true }, outcome: "ok" }
    ]);
    expect(t.state.decisions.started.map((s) => s.runId)).toEqual([runId, optimized.runId]);
  });

  it("starts the positional name, whatever opts.name says, as the runtime does", async () => {
    const t = decider();
    const opts = { name: "other", mode: "evaluate", candidates: [{ cover: 7 }] };
    await t.ctx.math.simulate("fbm", opts as Parameters<typeof t.ctx.math.simulate>[1]);
    await t.ctx.math.optimize("fbm", { name: "other" } as { detail?: boolean });
    expect(t.calls.map((c) => c.args.name)).toEqual(["fbm", "fbm"]);
  });

  it("reads a run the test registered, and says not found for any other", async () => {
    const t = decider();
    const { runId } = await t.ctx.math.optimize("fbm");
    const err = await refusal(() => t.ctx.math.run(runId));
    expect(err.message).toBe(`ctx.math: DecisionNotFound: decision run \`${runId}\` not found`);

    const run = {
      run: { run_id: runId, decision: "fbm", status: "done" },
      candidates: [],
      sensitivity: null
    } as unknown as DecisionRun;
    t.state.decisions.runs.set(runId, run);
    expect(await t.ctx.math.run(runId)).toBe(run);
    expect(t.callsTo("math.run").map((c) => c.args)).toEqual([{ runId }, { runId }]);
  });

  it("answers the newest registered run of a mode for latestRun, or null", async () => {
    const t = decider();
    expect(await t.ctx.math.latestRun("replenishment", { mode: "optimize" })).toBeNull();
    const run = (id: string, mode: string) =>
      ({
        run: { run_id: id, decision: "replenishment", mode, status: "done" }
      }) as unknown as DecisionRun;
    t.state.decisions.latest.push(
      run("r1", "optimize"),
      run("r2", "backtest"),
      run("r3", "optimize")
    );
    expect((await t.ctx.math.latestRun("replenishment", { mode: "optimize" }))?.run.run_id).toBe(
      "r3"
    );
    expect((await t.ctx.math.latestRun("replenishment", { mode: "backtest" }))?.run.run_id).toBe(
      "r2"
    );
    expect(await t.ctx.math.latestRun("other", { mode: "optimize" })).toBeNull();
  });

  it("reads a registered run's detail for detail, filtered as the route filters", async () => {
    const t = decider();
    const row = (candidate: number, entity: string, field: string, p50: number) => ({
      candidate,
      entity,
      t: 0,
      field,
      quantiles: { p50 }
    });
    t.state.decisions.details.set("r1", [
      row(0, "A", "actions.list_qty", 5),
      row(1, "A", "actions.list_qty", 7),
      row(1, "B", "actions.list_qty", 0),
      row(1, "A", "outputs.dark", 0)
    ]);
    const view = await t.ctx.math.detail("r1", { candidate: 1, field: "actions.list_qty" });
    expect(view.rows.map((r) => [r.entity, r.quantiles.p50])).toEqual([
      ["A", 7],
      ["B", 0]
    ]);
    expect(view.truncated).toBe(false);
    expect((await t.ctx.math.detail("r1", { candidate: 1, limit: 1 })).truncated).toBe(true);
    await expect(t.ctx.math.detail("missing")).rejects.toThrow(/DecisionNotFound/);
  });

  it("keeps live values and overrides apart, as the app, and removes only its own", async () => {
    const t = decider();
    t.state.decisions.live.values.push({
      entity: "b",
      parameter: "spend",
      value: 30,
      app: "ads",
      updatedAt: "2026-11-21T00:00:00Z"
    });
    const written = await t.ctx.math.setLiveParameters("fbm", {
      values: [{ entity: "a", parameter: "cover", value: 5 }],
      overrides: [{ entity: "a", parameter: "cover", value: 9 }]
    });
    expect(written).toEqual({ written: 2, removed: 0 });
    const removed = await t.ctx.math.setLiveParameters("fbm", {
      remove: {
        overrides: [{ entity: "a", parameter: "cover" }],
        values: [{ entity: "b", parameter: "spend" }]
      }
    });
    expect(removed).toEqual({ written: 0, removed: 1 });
    const live = await t.ctx.math.liveParameters("fbm");
    expect(live.overrides).toEqual([]);
    expect(live.values.map((r) => [r.entity, r.parameter, r.value, r.app])).toEqual([
      ["b", "spend", 30, "ads"],
      ["a", "cover", 5, "restock"]
    ]);
    expect(t.callsTo("math.setLiveParameters")[0].args.name).toBe("fbm");
  });

  it("reads no live rows before any write, and refuses without decisions.enabled", async () => {
    expect(await decider().ctx.math.liveParameters("fbm")).toEqual({ values: [], overrides: [] });
    const err = await refusal(() => echo().ctx.math.setLiveParameters("fbm", {}));
    expect(err.message).toBe(`ctx.math: ${REFUSALS.decisions.refusal}`);
  });
});
