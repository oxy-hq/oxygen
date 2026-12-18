// `ctx.tasks.enqueue` and `ctx.task` on the testing context: the target must
// be a function of the manifest marked `"task": true`, a queued key absorbs a
// second enqueue, and the host's argument checks and caps hold, in its words.

import { describe, expect, it } from "vitest";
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

const manifest = {
  slug: "ledger",
  functions: { seal: { route: true }, "run-pipeline": { task: true }, plain: { route: true } }
};

describe("ctx.tasks.enqueue", () => {
  it("queues a task-marked function and joins a live key", async () => {
    const t = createTestContext(manifest, { function: "seal" });
    const first = await t.ctx.tasks.enqueue("run-pipeline", { key: "wake:1", ref: "2026-12-18" });
    expect(first.deduped).toBe(false);
    const again = await t.ctx.tasks.enqueue("run-pipeline", { key: "wake:1" });
    expect(again).toEqual({ taskId: first.taskId, deduped: true, delaySeconds: 0 });
    expect(t.state.tasks.queued).toEqual([
      {
        taskId: first.taskId,
        function: "run-pipeline",
        key: "wake:1",
        ref: "2026-12-18",
        delaySeconds: 0
      }
    ]);
    expect(t.calls[0]).toMatchObject({
      op: "tasks.enqueue",
      args: { function: "run-pipeline", key: "wake:1", ref: "2026-12-18" }
    });

    // A finished task frees its key; the next enqueue is a new task.
    t.state.tasks.queued.length = 0;
    const later = await t.ctx.tasks.enqueue("run-pipeline", { key: "wake:1" });
    expect(later.deduped).toBe(false);
    expect(later.taskId).not.toBe(first.taskId);
  });

  it("refuses a target that is missing or not marked task, in the host's words", async () => {
    const t = createTestContext(manifest, { function: "seal" });
    const plain = await refusal(() => t.ctx.tasks.enqueue("plain", { key: "k" }));
    expect(plain.name).toBe(HOST_ERROR_NAME);
    expect(plain.message).toBe(
      'ctx.tasks.enqueue: TaskRefused: function `plain` is not marked `"task": true` in the build the production environment serves (add it to its oxy-app.json entry)'
    );
    const missing = await refusal(() => t.ctx.tasks.enqueue("nope", { key: "k" }));
    expect(missing.message).toBe(
      "ctx.tasks.enqueue: TaskRefused: this app has no function `nope` in the build the production environment serves"
    );
    expect(t.state.tasks.queued).toEqual([]);
  });

  it("checks the key, ref and delay as the host does", async () => {
    const t = createTestContext(manifest, { function: "seal" });
    const cases: [Parameters<typeof t.ctx.tasks.enqueue>[1], string][] = [
      [{ key: "" }, "`key` is required"],
      [{ key: "x".repeat(TASK_LIMITS.keyChars + 1) }, "`key` is 201 characters; the limit is 200"],
      [{ key: "k", ref: "r".repeat(201) }, "`ref` is 201 characters; the limit is 200."],
      [{ key: "k", delaySeconds: -1 }, "`delaySeconds` must be a whole number from 0 to 86400"],
      [{ key: "k", delaySeconds: 1.5 }, "`delaySeconds`"],
      [{ key: "k", delaySeconds: 86_401 }, "`delaySeconds`"]
    ];
    for (const [opts, words] of cases) {
      const err = await refusal(() => t.ctx.tasks.enqueue("run-pipeline", opts));
      expect(err.message).toContain("ctx.tasks.enqueue: TaskBadRequest: ");
      expect(err.message).toContain(words);
    }
    const unnamed = await refusal(() => t.ctx.tasks.enqueue("", { key: "k" }));
    expect(unnamed.message).toContain("the first argument must name one of this app's functions");
    // The limits themselves pass: characters, not bytes, and a whole day.
    await t.ctx.tasks.enqueue("run-pipeline", {
      key: "é".repeat(TASK_LIMITS.keyChars),
      delaySeconds: TASK_LIMITS.delaySeconds
    });
  });

  it("caps one invocation at eight enqueues, below the live cap", async () => {
    expect(TASK_LIMITS.perInvocation).toBe(8);
    expect(TASK_LIMITS.perInvocation).toBeLessThan(TASK_LIMITS.live);
    const t = createTestContext(manifest, { function: "seal" });
    for (let i = 0; i < TASK_LIMITS.perInvocation; i++) {
      await t.ctx.tasks.enqueue("run-pipeline", { key: `k${i}` });
    }
    const over = await refusal(() => t.ctx.tasks.enqueue("run-pipeline", { key: "k8" }));
    expect(over.message).toBe(
      "ctx.tasks.enqueue: TaskEnqueueLimit: this invocation exceeded the 8-enqueue limit of ctx.tasks.enqueue"
    );
  });

  it("refuses past the live cap, and a held key still joins", async () => {
    const t = createTestContext(manifest, { function: "seal" });
    for (let i = 0; i < TASK_LIMITS.live; i++) {
      t.state.tasks.queued.push({
        taskId: `seeded-${i}`,
        function: "run-pipeline",
        key: `k${i}`,
        ref: null,
        delaySeconds: 0
      });
    }
    const full = await refusal(() => t.ctx.tasks.enqueue("run-pipeline", { key: "new" }));
    expect(TASK_LIMITS.live).toBe(16);
    expect(full.message).toContain("TaskQueueFull: this app already has 16 live tasks");
    const held = await t.ctx.tasks.enqueue("run-pipeline", { key: "k7" });
    expect(held).toEqual({ taskId: "seeded-7", deduped: true, delaySeconds: 0 });
  });

  it("raises any delay under 5 s from a task's run, whatever it targets", async () => {
    expect(TASK_LIMITS.taskRunDelaySeconds).toBe(5);
    const manifest2 = {
      ...manifest,
      functions: { ...manifest.functions, seal: { route: true, task: true } }
    };
    const task = {
      key: "wake",
      attempt: 1,
      enqueuedBy: { function: "seal", invocationId: "i1" }
    };
    const t = createTestContext(manifest2, { function: "seal", task });
    const self = await t.ctx.tasks.enqueue("seal", { key: "again" });
    expect(self.delaySeconds).toBe(5);
    const other = await t.ctx.tasks.enqueue("run-pipeline", { key: "b", delaySeconds: 2 });
    expect(other.delaySeconds).toBe(5);
    const longer = await t.ctx.tasks.enqueue("run-pipeline", { key: "c", delaySeconds: 60 });
    expect(longer.delaySeconds).toBe(60);
    expect(t.state.tasks.queued.map((q) => q.delaySeconds)).toEqual([5, 5, 60]);
  });

  it("keeps the delay asked outside a task's run", async () => {
    const t = createTestContext(manifest, { function: "seal" });
    const now = await t.ctx.tasks.enqueue("run-pipeline", { key: "a" });
    expect(now.delaySeconds).toBe(0);
    const soon = await t.ctx.tasks.enqueue("run-pipeline", { key: "b", delaySeconds: 2 });
    expect(soon.delaySeconds).toBe(2);
  });
});

describe("ctx.task", () => {
  it("is absent unless the test hands one, then frozen", () => {
    expect(createTestContext(manifest, { function: "run-pipeline" }).ctx.task).toBeUndefined();
    const t = createTestContext(manifest, {
      function: "run-pipeline",
      task: {
        key: "wake:1",
        ref: "2026-12-18",
        attempt: 2,
        enqueuedBy: { function: "seal", invocationId: "inv-1" }
      }
    });
    expect(t.ctx.task).toEqual({
      key: "wake:1",
      ref: "2026-12-18",
      attempt: 2,
      enqueuedBy: { function: "seal", invocationId: "inv-1" }
    });
    expect(Object.isFrozen(t.ctx.task)).toBe(true);
    expect(Object.isFrozen(t.ctx.task?.enqueuedBy)).toBe(true);
  });
});
