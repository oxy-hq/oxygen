import assert from "node:assert/strict";
import { test } from "node:test";
import type { ProcResult, Spawner } from "./proof-sandbox.ts";
import {
  DEADLINE_SLACK_MS,
  KubectlSandbox,
  MIN_START_MS,
  STAGING_MARGIN_MS
} from "./proof-sandbox.ts";
import { type Call, deletes, done, fakeSpawner, sandboxJob } from "./proof-test-support.ts";

// --- the round's deadline and the claim's own expiry, on an injected clock ------------------

const MIN = 60_000;
const T0 = Date.parse("2026-12-16T10:00:00.000Z");
/** A clock the test moves by hand; a fake spawner advances it to stand for time passing. */
function clock(start = T0) {
  const c = { t: start, now: () => c.t };
  return c;
}
const timeoutSecs = (calls: Call[]): number[] =>
  calls
    .filter((c) => c.argv.includes("timeout"))
    .map((c) => Number(c.argv[c.argv.indexOf("timeout") + 3]));

test("deadline: a proof that would start with under 4 minutes left is skipped, and claims no pod", async () => {
  const clk = clock();
  const { sp, calls } = fakeSpawner();
  const job = sandboxJob({ deadlineAt: T0 + MIN_START_MS - 1 });
  const r = await new KubectlSandbox({ spawner: sp, now: clk.now }).run(job);
  assert.equal(r.skipped, "no time left in the round");
  assert.equal(calls.filter((c) => c.argv.includes("create")).length, 0);
  const ok = fakeSpawner();
  const r2 = await new KubectlSandbox({ spawner: ok.sp, now: clk.now }).run(
    sandboxJob({ deadlineAt: T0 + MIN_START_MS })
  );
  assert.equal(r2.skipped, undefined, "exactly 4 minutes left still starts");
});

test("deadline: a run's timeout is the job's, cut to the time left minus the staging margin", async () => {
  const clk = clock();
  const plenty = fakeSpawner();
  await new KubectlSandbox({ spawner: plenty.sp, now: clk.now }).run(
    sandboxJob({ timeoutMs: 600_000, deadlineAt: T0 + 60 * MIN })
  );
  assert.deepEqual(
    timeoutSecs(plenty.calls),
    [600],
    "far from the deadline the job's timeout stands"
  );
  const tight = fakeSpawner();
  await new KubectlSandbox({ spawner: tight.sp, now: clk.now }).run(
    sandboxJob({ timeoutMs: 600_000, deadlineAt: T0 + 10 * MIN })
  );
  assert.deepEqual(timeoutSecs(tight.calls), [(10 * MIN - STAGING_MARGIN_MS) / 1000]);
});

test("deadline: the merge-base run is skipped when the head run used the time, and the result says so", async () => {
  const clk = clock();
  const { sp, calls } = fakeSpawner((c) => {
    if (c.argv.includes("timeout")) clk.t += 8 * MIN; // the head run takes 8 of the 10 minutes
    if (c.argv.includes("cat-file")) return done("", 0);
    return undefined;
  });
  const r = await new KubectlSandbox({ spawner: sp, now: clk.now }).run(
    sandboxJob({ runBase: true, timeoutMs: 600_000, deadlineAt: T0 + 10 * MIN })
  );
  assert.equal(r.skipped, undefined);
  assert.equal(r.head.exit, 101);
  assert.equal(r.base, undefined);
  assert.match(r.baseNote ?? "", /merge-base run was skipped: no time left in the round/);
  assert.equal(calls.filter((c) => c.argv.includes("timeout")).length, 1);
  assert.equal(deletes(calls).length, 1, "the claim is still deleted");
});

test("deadline: with room for a second run the merge-base run happens, on the time that is left", async () => {
  const clk = clock();
  const { sp, calls } = fakeSpawner((c) => {
    if (c.argv.includes("timeout")) clk.t += 2 * MIN;
    if (c.argv.includes("cat-file")) return done("", 0);
    return undefined;
  });
  const r = await new KubectlSandbox({ spawner: sp, now: clk.now }).run(
    sandboxJob({ runBase: true, timeoutMs: 600_000, deadlineAt: T0 + 20 * MIN })
  );
  assert.notEqual(r.base, undefined);
  assert.equal(r.baseNote, undefined);
  assert.deepEqual(timeoutSecs(calls), [600, 600]);
  const later = fakeSpawner((c) => {
    if (c.argv.includes("timeout")) clk.t += 5 * MIN;
    if (c.argv.includes("cat-file")) return done("", 0);
    return undefined;
  });
  clk.t = T0;
  await new KubectlSandbox({ spawner: later.sp, now: clk.now }).run(
    sandboxJob({ runBase: true, timeoutMs: 600_000, deadlineAt: T0 + 14 * MIN })
  );
  assert.deepEqual(timeoutSecs(later.calls), [600, 420], "the second is cut to 14 - 5 - 2 minutes");
});

test("deadline: no time for even the head run after waiting for a pod is skipped", async () => {
  const clk = clock();
  const { sp, calls } = fakeSpawner((c) => {
    if (c.argv.includes("wait")) clk.t += 4 * MIN; // the pool was slow
    return undefined;
  });
  const r = await new KubectlSandbox({ spawner: sp, now: clk.now }).run(
    sandboxJob({ deadlineAt: T0 + 6 * MIN })
  );
  assert.equal(r.skipped, "no time left in the round");
  assert.equal(calls.filter((c) => c.argv.includes("timeout")).length, 0);
  assert.equal(deletes(calls).length, 1);
});

// --- the claim's hard expiry and the cancelled review's cleanup -----------------------------

const claimSpec = (calls: Call[]) =>
  JSON.parse(calls.find((c) => c.argv.includes("create"))?.opts?.input ?? "{}").spec;

test("claim: expires on its own at now plus the proof's whole allowance, and is deleted at that time", async () => {
  const clk = clock();
  const { sp, calls } = fakeSpawner();
  await new KubectlSandbox({ spawner: sp, now: clk.now }).run(
    sandboxJob({ timeoutMs: 600_000, claimWaitMs: 60_000, runBase: true })
  );
  const { lifecycle } = claimSpec(calls);
  assert.equal(lifecycle.shutdownPolicy, "Delete");
  // 60 s to a pod, two runs of 10 minutes each with 2 minutes of staging, 3 minutes slack.
  const allowance = 60_000 + 2 * (600_000 + STAGING_MARGIN_MS) + 3 * MIN;
  assert.equal(lifecycle.shutdownTime, new Date(T0 + allowance).toISOString());
});

test("claim: a head-only job's allowance is one run", async () => {
  const clk = clock();
  const { sp, calls } = fakeSpawner();
  await new KubectlSandbox({ spawner: sp, now: clk.now }).run(
    sandboxJob({ timeoutMs: 600_000, claimWaitMs: 60_000, runBase: false })
  );
  const allowance = 60_000 + (600_000 + STAGING_MARGIN_MS) + 3 * MIN;
  assert.equal(claimSpec(calls).lifecycle.shutdownTime, new Date(T0 + allowance).toISOString());
});

test("claim: never expires later than the round's deadline plus five minutes", async () => {
  const clk = clock();
  const { sp, calls } = fakeSpawner();
  const deadlineAt = T0 + 10 * MIN;
  await new KubectlSandbox({ spawner: sp, now: clk.now }).run(
    sandboxJob({ timeoutMs: 600_000, runBase: true, deadlineAt })
  );
  assert.equal(
    claimSpec(calls).lifecycle.shutdownTime,
    new Date(deadlineAt + DEADLINE_SLACK_MS).toISOString()
  );
});

test("releaseAll: aborts the proof in flight and deletes its outstanding claim, bounded to a few seconds", async () => {
  const calls: Call[] = [];
  let created!: () => void;
  const claimed = new Promise<void>((r) => (created = r));
  const sp: Spawner = {
    async run(argv, opts) {
      calls.push({ argv, opts });
      if (argv.includes("create"))
        return done("sandboxclaim.extensions.agents.x-k8s.io/proof-cancelled\n");
      if (argv.includes("wait")) {
        // The claim is registered by now. A pod that never comes: only an abort ends this.
        created();
        return new Promise<ProcResult>((resolve) =>
          opts?.signal?.addEventListener("abort", () => resolve(done("", null)), { once: true })
        );
      }
      return done("");
    },
    async pipe() {
      return done("");
    }
  };
  const sandbox = new KubectlSandbox({ spawner: sp });
  const inFlight = sandbox.run(sandboxJob({ claimWaitMs: 600_000 }));
  await claimed;
  await KubectlSandbox.releaseAll();
  const first = deletes(calls)[0];
  assert.ok(first, "a delete was issued before the run finished on its own");
  assert.ok(first.argv.includes("proof-cancelled"));
  assert.ok(first.argv.includes("--wait=false"));
  assert.ok((first.opts?.timeoutMs ?? Infinity) <= 5000, "the cleanup is bounded");
  const r = await inFlight;
  assert.ok(r.skipped, "the aborted proof ends as skipped");
  const again = deletes(calls).length;
  await KubectlSandbox.releaseAll();
  assert.equal(deletes(calls).length, again, "nothing outstanding means no further delete");
});

test("releaseAll: a sandbox that was released refuses to start another proof", async () => {
  const { sp, calls } = fakeSpawner();
  const sandbox = new KubectlSandbox({ spawner: sp });
  await sandbox.release();
  const r = await sandbox.run(sandboxJob());
  assert.ok(r.skipped);
  assert.equal(calls.filter((c) => c.argv.includes("tee")).length, 0);
});
