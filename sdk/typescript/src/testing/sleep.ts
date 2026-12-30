/**
 * `ctx.sleep(ms)` in the testing context, under the host's rules: `ms` must be a finite
 * number, 0 or more (a `TypeError` otherwise, as the isolate's wrapper
 * throws), and no longer than the function's timeout (an `Error` with the
 * host's text).
 *
 * The host also refuses a wait that would end within 250 ms of the run's
 * deadline. A testing context has no run clock, so that refusal is not
 * reproduced: the function's timeout is the cap.
 *
 * The wait is real by default, so `oxyc fn dev` waits as production does.
 * A unit test that should not wait passes `sleep` in the context options:
 * `createTestContext(manifest, { function, sleep: async () => {} })`. Either
 * way every granted wait is recorded on `state.sleeps`, in order.
 */

import type { ManifestLike } from "./gates";

/** What a granted `ctx.sleep` does: wait `ms`, or stand in for the wait. */
export type TestSleep = (ms: number) => Promise<void>;

/** The host's ceiling on any function's timeout, in seconds. */
const TIMEOUT_CEILING_SECONDS = 300;
/** A route function's default timeout on the server. */
const ROUTE_DEFAULT_SECONDS = 10;

/**
 * The function's timeout as the server resolves it: `timeoutSeconds`, else
 * 300 s for a pipeline source and 10 s for anything else, at most 300 s.
 */
export function functionTimeoutMs(manifest: ManifestLike, name: string): number {
  const entry = manifest.functions?.[name] ?? {};
  const given = entry.timeoutSeconds;
  const fallback = entry.pipelineSource === true ? TIMEOUT_CEILING_SECONDS : ROUTE_DEFAULT_SECONDS;
  const seconds = typeof given === "number" && given > 0 ? given : fallback;
  return Math.min(seconds, TIMEOUT_CEILING_SECONDS) * 1000;
}

const realWait: TestSleep = (ms) =>
  new Promise<void>((resolve) => {
    setTimeout(resolve, ms);
  });

/** The `ctx.sleep` a testing context hands out. */
export function createSleep(
  timeoutMs: number,
  slept: number[],
  wait: TestSleep = realWait
): (ms: number) => Promise<void> {
  return async (ms: number) => {
    if (typeof ms !== "number" || !Number.isFinite(ms) || ms < 0) {
      throw new TypeError(
        `ctx.sleep: ms must be a finite number of milliseconds, 0 or more (got ${String(ms)})`
      );
    }
    if (ms > timeoutMs) {
      throw new Error(
        `ctx.sleep: ${ms} ms is longer than the function's timeout of ${timeoutMs} ms`
      );
    }
    slept.push(ms);
    await wait(ms);
  };
}
