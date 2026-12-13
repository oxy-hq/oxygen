// `ctx.llm.complete` on the testing context: the gate refuses in the host's
// words, the answer comes from the `llm` option, and the host's 20-call cap
// holds. Beside `context.test.ts`, which keeps the other host ops.

import { describe, expect, it } from "vitest";
import { createTestContext } from "./context";
import { REFUSALS } from "./host-contract";
import { HOST_ERROR_NAME } from "./host-error";

async function refusal(call: () => Promise<unknown>): Promise<Error> {
  try {
    await call();
  } catch (err) {
    return err as Error;
  }
  throw new Error("resolved instead of refusing");
}

describe("ctx.llm.complete", () => {
  const granted = { slug: "intake", functions: { f: { llm: { enabled: true } }, g: {} } };
  const answer = {
    text: '{"ok":true}',
    json: { ok: true },
    model: "claude-sonnet",
    stopReason: "end_turn" as const,
    usage: { inputTokens: 7, outputTokens: 3, cacheReadTokens: 0, cacheWriteTokens: 0 }
  };
  const request = { content: [{ type: "text" as const, text: "hi" }] };

  it("refuses without llm.enabled, with the label an app matches on", async () => {
    const t = createTestContext(granted, { function: "g", llm: () => answer });
    const err = await refusal(() => t.ctx.llm.complete(request));
    expect(err.name).toBe(HOST_ERROR_NAME);
    expect(err.message).toBe(`ctx.llm.complete: ${REFUSALS.llm.refusal}`);
    expect(err.message).toContain("LlmCapabilityMissing");
    expect(t.calls).toMatchObject([{ op: "llm.complete", outcome: "refused" }]);
  });

  it("answers from the option the test supplies and records the call", async () => {
    const seen: unknown[] = [];
    const t = createTestContext(granted, {
      function: "f",
      llm: async (r) => {
        seen.push(r);
        return answer;
      }
    });
    expect(await t.ctx.llm.complete(request)).toEqual(answer);
    expect(seen).toEqual([request]);
    expect(t.callsTo("llm.complete")).toMatchObject([{ args: request, outcome: "ok" }]);
  });

  it("says plainly when the test gave no answer", async () => {
    const t = createTestContext(granted, { function: "f" });
    const err = await refusal(() => t.ctx.llm.complete(request));
    expect(err.message).toContain("no llm answer was given to the testing context");
    expect(err.name).not.toBe(HOST_ERROR_NAME);
  });

  it("refuses the 21st call, as the host does, and answers the first 20", async () => {
    let asked = 0;
    const t = createTestContext(granted, {
      function: "f",
      llm: () => {
        asked += 1;
        return answer;
      }
    });
    for (let i = 0; i < 20; i += 1) await t.ctx.llm.complete(request);
    const err = await refusal(() => t.ctx.llm.complete(request));
    expect(err.name).toBe(HOST_ERROR_NAME);
    expect(err.message).toBe(
      "ctx.llm.complete: LlmCallLimit: this invocation exceeded the 20-call limit of ctx.llm.complete"
    );
    expect(asked).toBe(20);
  });
});
