/**
 * Steps 10–12 of the sandbox loop: a third sandbox created with `--preset
 * full`, and the host ops no CI sandbox runs yet
 * (`internal-docs/2026-12-08-custom-app-e2e-testability-design.md` §5.1).
 * `platform-canary-sandbox-loop.mjs` runs them after its own nine.
 */

import {
  assertJson,
  assertStatus,
  deleteSandbox,
  oxyc,
  parseJsonOrThrow,
  publishSandbox
} from "./platform-canary-sandbox-oxyc.mjs";

/** The `--preset full` sandbox (steps 10–12): its own OLTP branch, empty secrets. */
export const SANDBOX_C = "dev-loop-c";

/**
 * Sandbox C, created with `--preset full` (plan: `internal-docs/2026-12-08-
 * custom-app-e2e-testability-design.md` §5.1): `oltp=branch` gives it an OLTP
 * branch of its own (`OXY_OLTP_PROVIDER=local` cuts one as a database on the
 * same server), and `secrets=empty` makes it read only its own secret path.
 *
 *   oltp_roundtrip      -> oltp.exec/query on the sandbox's own branch
 *   oltp_transaction    -> tx.begin_oltp … tx.commit/rollback on that branch
 *   sql_stream          -> query_stream, a production read
 *   secrets_roundtrip   -> secrets.set into the sandbox's own path
 *
 * `secrets_roundtrip` reads the value an EARLIER run wrote, so C is checked
 * twice (step 11): the first run must fail on exactly that step — production
 * has written the key on every run, so a sandbox that read production's value
 * would pass here — and the second must pass, which only the first run's own
 * `ctx.secrets.set` landing in the sandbox's path can make happen. Neither
 * run may hold anything: every op above is real in C. What the first run does
 * NOT prove is `secrets=empty` itself: the key is not marked `shared` and
 * staging holds no value, so a default sandbox would fail that run too.
 */
export const STEPS_C = ["sql_stream", "oltp_roundtrip", "oltp_transaction", "secrets_roundtrip"];
/** The step C's first run fails on, and the message it fails with (steps.ts). */
export const FIRST_RUN_FAILS_C = "secrets_roundtrip";
export const FIRST_RUN_ERROR_C = /no earlier ctx\.secrets\.set reached it/;

/**
 * Host ops CI does not exercise in any sandbox, each with why. The self-test
 * holds every op in the canary's `STEP_OPS` to exactly one of: run by a
 * sandbox step CI runs, the op sandbox B asserts is held, or listed here.
 * It also fails when a listed op becomes covered, so this list only shrinks
 * (design §5.1, the coverage ratchet).
 */
export const SANDBOX_UNCOVERED = {
  "warehouse.insert":
    "warehouse_insert is sandbox B's held step; its first op (warehouse.exec) is held, so insert is never reached",
  "warehouse.query":
    "warehouse_readback and airhouse_reads read tables production's write steps made; no sandbox step writes a warehouse destination of its own yet",
  "warehouse.upsert":
    "upsert_refusal asserts production's refusal; in a sandbox the hold layer would answer first, which no step asserts yet",
  "tx.begin":
    "tx_refusal asserts production's refusal of a warehouse transaction; not yet asserted in a sandbox",
  "storage.put":
    "storage_roundtrip is OMITTED_IN_CI: the presigned PUT cannot reach loopback MinIO",
  "storage.get": "storage_roundtrip is OMITTED_IN_CI",
  "storage.getUploadUrl": "storage_roundtrip is OMITTED_IN_CI",
  "storage.head": "storage_roundtrip is OMITTED_IN_CI",
  "storage.copy": "storage_roundtrip is OMITTED_IN_CI",
  "storage.getDownloadUrl": "storage_roundtrip is OMITTED_IN_CI",
  "storage.list": "storage_roundtrip is OMITTED_IN_CI",
  "storage.delete": "storage_roundtrip is OMITTED_IN_CI",
  fetch:
    "check_in posts to production's All Quiet URL and storage_roundtrip is OMITTED_IN_CI; a sandbox fetch to a non-allowlisted host is held, which no step asserts yet"
};

/** `env show` for `name` as the token, parsed. */
function showSandbox(ctx, name) {
  const call = oxyc(ctx, ["env", "show", ctx.app, name, "--target", ctx.target, "--json"]);
  assertStatus(call, 0, `env show ${name}`);
  return { call, env: parseJsonOrThrow(call, `env show ${name}`) };
}

/**
 * Wait until `name`'s own OLTP branch reports `ready`: a `ctx.oltp` call is
 * refused until then. Polls the condition, never a fixed sleep; `failed`
 * ends the wait at once, and the deadline only bounds a branch that never
 * settles.
 */
async function waitForOltpBranch(ctx, name) {
  const deadline = Date.now() + ctx.checkTimeoutSeconds * 1000;
  for (;;) {
    const { call, env } = showSandbox(ctx, name);
    const status = env.oltp_branch?.status;
    if (status === "ready") return env;
    assertJson(
      call,
      status !== "failed",
      `${name}'s OLTP branch failed: ${JSON.stringify(env.oltp_branch)}`
    );
    assertJson(
      call,
      Date.now() < deadline,
      `${name}'s OLTP branch was still ${status ?? "absent"} after ${ctx.checkTimeoutSeconds}s`
    );
    await new Promise((r) => setTimeout(r, 1000));
  }
}

/** `checks run` on `name` as the token: the report and its one check. */
function runCheck(ctx, name, expectedExit) {
  const call = oxyc(ctx, [
    "checks",
    "run",
    ctx.app,
    "--app-env",
    name,
    "--target",
    ctx.target,
    "--timeout",
    String(ctx.checkTimeoutSeconds),
    "--json"
  ]);
  assertStatus(call, expectedExit, `checks run on ${name}`);
  const report = parseJsonOrThrow(call, `checks run on ${name}`);
  assertJson(call, report.environment === name, `report.environment was ${report.environment}`);
  assertJson(
    call,
    report.checks?.length === 1,
    `expected one check: ${JSON.stringify(report.checks)}`
  );
  const check = report.checks[0];
  assertJson(call, Boolean(check.invocationId), `no invocationId on ${name}'s check`);
  return { call, check };
}

/** Nothing `invocationId` called was held, and the row is `name`'s. */
function assertNothingHeld(ctx, name, invocationId) {
  const held = oxyc(ctx, [
    "invocations",
    "held",
    ctx.app,
    invocationId,
    "--target",
    ctx.target,
    "--json"
  ]);
  assertStatus(held, 0, `invocations held for ${name}'s check`);
  const payload = parseJsonOrThrow(held, `invocations held for ${name}'s check`);
  assertJson(held, payload.environment === name, `held.environment was ${payload.environment}`);
  assertJson(
    held,
    (payload.held ?? []).length === 0,
    `${name} held a write it should not have: ${JSON.stringify(payload.held)}`
  );
}

export async function step10(ctx, state) {
  const call = oxyc(ctx, [
    "env",
    "create",
    ctx.app,
    SANDBOX_C,
    "--preset",
    "full",
    "--target",
    ctx.target,
    "--json"
  ]);
  assertStatus(call, 0, `create ${SANDBOX_C} --preset full`);
  const created = parseJsonOrThrow(call, `create ${SANDBOX_C}`);
  assertJson(
    call,
    created.planes?.oltp === "branch" && created.planes?.secrets === "empty",
    `${SANDBOX_C}'s planes were ${JSON.stringify(created.planes)}, not oltp=branch secrets=empty`
  );

  await publishSandbox(ctx, state, SANDBOX_C, `sbx-loop-c-${Date.now()}`);
  const ready = await waitForOltpBranch(ctx, SANDBOX_C);
  assertJson(
    call,
    !ready.oltp_schema,
    `${SANDBOX_C} has a staging-branch schema as well as its own branch: ${JSON.stringify(ready.oltp_schema)}`
  );

  const secret = oxyc(ctx, [
    "env",
    "secret",
    "set",
    ctx.app,
    "CANARY_STEPS",
    "--app-env",
    SANDBOX_C,
    "--value",
    STEPS_C.join(","),
    "--target",
    ctx.target,
    "--json"
  ]);
  assertStatus(secret, 0, `set CANARY_STEPS for ${SANDBOX_C}`);
}

export async function step11(ctx, state) {
  // First run: everything before secrets_roundtrip passes on C's own branch,
  // and secrets_roundtrip fails — C sees no value, though production has one.
  const first = runCheck(ctx, SANDBOX_C, 9);
  assertJson(
    first.call,
    first.check.passed === false && FIRST_RUN_ERROR_C.test(first.check.error ?? ""),
    `${SANDBOX_C}'s first run should fail on ${FIRST_RUN_FAILS_C} with no earlier value; got ${JSON.stringify(first.check)}`
  );
  assertNothingHeld(ctx, SANDBOX_C, first.check.invocationId);

  // Second run: the first run's ctx.secrets.set landed in C's own path.
  const second = runCheck(ctx, SANDBOX_C, 0);
  assertJson(
    second.call,
    second.check.passed === true,
    `${SANDBOX_C}'s second run did not pass: ${JSON.stringify(second.check)}`
  );
  assertNothingHeld(ctx, SANDBOX_C, second.check.invocationId);
  state.invocationC = second.check.invocationId;
}

export async function step12(ctx) {
  const del = deleteSandbox(ctx, SANDBOX_C);
  assertStatus(del, 0, `delete ${SANDBOX_C}`);
  const result = parseJsonOrThrow(del, `delete ${SANDBOX_C}`);
  assertJson(del, result.status === "deleted", `delete ${SANDBOX_C}: status was ${result.status}`);
  const show = oxyc(ctx, ["env", "show", ctx.app, SANDBOX_C, "--target", ctx.target, "--json"]);
  assertStatus(show, 5, `env show ${SANDBOX_C} after delete`);
}
