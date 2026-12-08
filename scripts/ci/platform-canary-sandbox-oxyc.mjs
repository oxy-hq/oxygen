/**
 * The `oxyc` calls the sandbox loop makes, captured, and the assertions it
 * makes on them: shared by `platform-canary-sandbox-loop.mjs` (steps 1–9) and
 * `platform-canary-sandbox-full.mjs` (steps 10–12). Every assertion is on a
 * JSON field or an exit code, never on stderr text (`oxyc exit-codes`).
 */

import { spawnSync } from "node:child_process";

// ── oxyc, captured ──────────────────────────────────────────────────────────

/** Shell `node <oxyc> <args>` with `bearer` as `OXY_TOKEN`; stdout and stderr captured, never inherited. */
export function run(ctx, bearer, args, { cwd } = {}) {
  const cmd = ["node", ctx.oxyc, ...args];
  const r = spawnSync(cmd[0], cmd.slice(1), {
    cwd: cwd ?? ctx.appDir,
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
    env: { ...process.env, OXY_TOKEN: bearer, OXY_CREDENTIALS_PATH: ctx.credentialsPath }
  });
  return { cmd, status: r.status ?? -1, stdout: r.stdout ?? "", stderr: r.stderr ?? "" };
}

/** `oxyc` as the sandbox agent token: every step of the loop. */
export function oxyc(ctx, args, opts) {
  return run(ctx, ctx.agentToken, args, opts);
}

/** `oxyc` as the staff bearer: only what `STAFF_ONLY` lists. */
export function staff(ctx, args, opts) {
  return run(ctx, ctx.token, args, opts);
}

export class StepFailure extends Error {
  constructor(detail, call) {
    super(detail);
    this.call = call;
  }
}

export function assertStatus(call, expected, label) {
  if (call.status !== expected) {
    throw new StepFailure(`${label}: expected exit ${expected}, got ${call.status}`, call);
  }
}

export function assertJson(call, cond, label) {
  if (!cond) throw new StepFailure(label, call);
}

export function parseJsonOrThrow(call, label) {
  try {
    return JSON.parse(call.stdout);
  } catch {
    throw new StepFailure(`${label}: stdout is not JSON`, call);
  }
}

export function arraysEqual(a, b) {
  return (
    Array.isArray(a) && Array.isArray(b) && a.length === b.length && a.every((x, i) => x === b[i])
  );
}

/** `oxyc env delete … --wait`, by `as`: the token (`oxyc`) in step 9, `staff` for cleanup. */
export function deleteSandbox(ctx, name, as = oxyc) {
  return as(ctx, [
    "env",
    "delete",
    ctx.app,
    name,
    "--yes",
    "--wait",
    "--target",
    ctx.target,
    "--json"
  ]);
}

export async function publishSandbox(ctx, state, name, buildId) {
  const call = oxyc(
    ctx,
    [
      "publish",
      "--app-env",
      name,
      "--build-id",
      buildId,
      "--target",
      ctx.target,
      "--org",
      ctx.org,
      "--project",
      ctx.project,
      "--json"
    ],
    { cwd: ctx.appDir }
  );
  assertStatus(call, 0, `publish to ${name}`);
  const result = parseJsonOrThrow(call, `publish to ${name}`);
  assertJson(
    call,
    result.channel === "sandbox",
    `publish to ${name}: channel was ${result.channel}`
  );
  assertJson(
    call,
    result.environment === name,
    `publish to ${name}: environment was ${result.environment}`
  );
  assertJson(
    call,
    result.build_id === buildId,
    `publish to ${name}: build_id was ${result.build_id}`
  );
  state.buildIds[name] = buildId;

  const show = oxyc(ctx, ["env", "show", ctx.app, name, "--target", ctx.target, "--json"]);
  assertStatus(show, 0, `env show ${name}`);
  const shown = parseJsonOrThrow(show, `env show ${name}`);
  assertJson(show, shown.build_id === buildId, `env show ${name}: build_id was ${shown.build_id}`);
}
