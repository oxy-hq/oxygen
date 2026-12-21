// The test context's `ctx.llm`, out of `context.ts`: gated as the host gates it (the
// `llm` capability, the 20-call cap, then the blocks of `content`), answered from the
// `llm` option the test gives.

import type {
  LlmCompleteRequest,
  LlmCompleteResult,
  OxyLlmApi
} from "../custom-app/function-context";
import type { HostOpImpl } from "./context";
import type { FunctionGates } from "./gates";
import { type HostOp, REFUSALS, SURFACES } from "./host-contract";
import { contextError, hostError, refuse } from "./host-error";
import { checkLlmBlocks } from "./llm-blocks";
import type { StoredObject } from "./stores";

/** `MAX_LLM_CALLS_PER_INVOCATION` in `host/llm_op.rs`. */
const MAX_LLM_CALLS = 20;

/** What the fake `ctx.llm` reads from the test context it is built in. */
export interface LlmDeps {
  op: (name: HostOp, args: Record<string, unknown>, impl: HostOpImpl) => Promise<unknown>;
  gates: FunctionGates;
  /** The answer the test supplied (`createTestContext`'s `llm`). */
  answer:
    | ((request: LlmCompleteRequest) => LlmCompleteResult | Promise<LlmCompleteResult>)
    | undefined;
  storage: Map<string, StoredObject>;
  /** Throws `ctx.storage.get`'s refusal when the function lacks `storage.read`. */
  requireStorageRead(): void;
}

/** `ctx.llm` as `__buildCtx` binds it: one call is one op, counted per invocation. */
export function fakeLlm(deps: LlmDeps): OxyLlmApi {
  let calls = 0;
  return {
    complete: ((request: LlmCompleteRequest) =>
      deps.op("llm.complete", { ...request }, async (a) => {
        if (!deps.gates.llm) throw refuse(SURFACES.llm, REFUSALS.llm);
        calls += 1;
        if (calls > MAX_LLM_CALLS) {
          throw hostError(
            SURFACES.llm,
            `LlmCallLimit: this invocation exceeded the ${MAX_LLM_CALLS}-call limit of ctx.llm.complete`
          );
        }
        checkLlmBlocks(
          {
            storage: deps.storage,
            requireStorageRead: deps.requireStorageRead,
            bad: (why) => hostError(SURFACES.llm, `LlmBadRequest: ${why}`),
            storageRefusal: (message) => hostError(SURFACES.llm, message)
          },
          a.content
        );
        if (!deps.answer) {
          throw contextError(
            "no llm answer was given to the testing context: pass `llm: (request) => result` to createTestContext"
          );
        }
        return deps.answer(a as unknown as LlmCompleteRequest);
      })) as OxyLlmApi["complete"]
  };
}
