/**
 * `oxyc pipeline status | run | reset | rewind` — an app pipeline (an
 * `oxy-app.json` `pipelines` entry) in one app environment
 * (`internal-docs/2026-12-24-airconductor-pipelines-design.md` §8.1).
 *
 *   GET  /api/customer-apps/{id}/environments/{env}/pipelines                 → {environment, pipelines}
 *   GET  /api/customer-apps/{id}/environments/{env}/pipelines/{p}             → <status>
 *   POST /api/customer-apps/{id}/environments/{env}/pipelines/{p}/run         → 202 new | 200 joined
 *   POST /api/customer-apps/{id}/environments/{env}/pipelines/{p}/reset       {confirm: p} → 202
 *   POST /api/customer-apps/{id}/environments/{env}/pipelines/{p}/rewind      {resources?, to: {cursor}, force?} → 202
 *
 * `{env}` is `--app-env`, production when left out. A status never carries a
 * cursor, only whether one is kept and its size.
 *
 * **Run** is single-flight on the server: while an incremental run is queued
 * or running, nothing new starts and the answer names that run
 * (`joined: true`). Both are exit 0.
 *
 * **Reset drops every table of the pipeline** and clears every resource's
 * cursor, so it prints what it will drop and asks first; off a terminal, or
 * under an agent, it refuses (exit 8) unless `--yes`. The server checks the
 * pipeline's name again (`confirm`).
 *
 * **Rewind** moves the named resources' cursor (`--cursor <json>`), or clears
 * it (`--clear`), so the next run pulls from there. The server refuses one
 * whose re-pull would land rows twice (`409 rewind_would_duplicate`) unless
 * `--force`.
 *
 * **Who.** Oxy staff only, for now: the routes sit behind the staff app
 * console's guards (a platform App Operator grant, not a per-app admin), and
 * `resolveApp` lists apps through the staff listing. An app's own admins get
 * these in phase 4 of the design. A `403` from the lookup or a route says so
 * (`staffOnly`).
 */

import { parseJson, request } from "../api/request.js";
import { parseAppEnv } from "../apps/environment.js";
import { ensureOk, resolveApp, staffCreds } from "../apps/resolve.js";
import { refuseSandboxToken } from "../apps/sandbox-token.js";
import type { Context } from "../context/resolve.js";
import { confirm } from "../ui/confirm.js";
import { CliError, ExitCode, usageError } from "../util/errors.js";

/** One run, as a status shows it (`pipeline_status::RunView`). */
export interface PipelineRun {
  id: string;
  kind: string;
  trigger: string;
  status: string;
  createdAt: string;
  startedAt: string | null;
  finishedAt: string | null;
  pagesDone: number;
  currentResource: string | null;
  coalescedFires: number;
  rowsByTable: Record<string, number>;
  errorCode: string | null;
  errorText: string | null;
  /**
   * The latest failed attempt of one of the run's pages, retried or not
   * (`pipeline_status::PageErrorView`). Absent from a server older than it.
   */
  lastPageError?: PipelinePageError | null;
}

/** A run's latest failed page attempt (`pipeline_status::PageErrorView`). */
export interface PipelinePageError {
  code: string;
  /** At most 300 characters, credentials redacted. */
  message: string | null;
  resource: string | null;
  /** The attempt that failed, from 1. */
  attempt: number | null;
  at: string;
}

/** One declared resource (`pipeline_status::ResourceView`). */
export interface PipelineResource {
  name: string;
  disposition: string;
  cursor: { present: boolean; bytes: number };
  epoch: number;
  version: number;
  tables: string[];
  updatedAt: string | null;
}

/** `GET …/pipelines/{p}` (`pipeline_status::PipelineStatus`). */
export interface PipelineStatus {
  name: string;
  source: string | null;
  problem: string | null;
  running: boolean;
  liveRuns: PipelineRun[];
  lastRun: PipelineRun | null;
  schedule: {
    cron: string;
    timezone: string;
    enabled: boolean;
    nextRunAt: string | null;
    lastFiredAt: string | null;
    lastError: string | null;
  } | null;
  resources: PipelineResource[];
}

/** What run, reset and rewind answer. */
export interface PipelineAccepted {
  runId: string;
  kind: string;
  pipeline: string;
  environment: string;
  /** `run` only: an incremental run was already live, and no second one started. */
  joined?: boolean;
}

interface Target {
  base: string;
  env: string;
  creds: ReturnType<typeof staffCreds>;
}

const PIPELINE_NAME_RE = /^[a-z][a-z0-9_]{0,51}$/;
const NONE = "—";

const write = (text: string): void => {
  process.stdout.write(`${text}\n`);
};
const note = (text: string): void => {
  process.stderr.write(`${text}\n`);
};

/** A pipeline name as the manifest allows it, before any request. */
function checkPipelineName(name: string): void {
  if (!PIPELINE_NAME_RE.test(name)) {
    throw usageError(
      `"${name}" is not a pipeline name`,
      "a pipeline name is lowercase letters, digits and _, starting with a letter (oxyc pipeline status <app> lists them)"
    );
  }
}

/**
 * Credentials, the sandbox refusal and the app id: everything before the
 * first request. The sandbox agent token's allow-list
 * (`oxy_custom_apps::sandbox_reach`) names no pipeline route, so the server
 * answers it `404` on every one; it is refused here instead, before a request.
 */
async function target(
  ctx: Context,
  verb: string,
  app: string,
  appEnv: string | undefined
): Promise<Target> {
  const env = appEnv === undefined ? "production" : parseAppEnv(appEnv);
  const creds = staffCreds(ctx);
  refuseSandboxToken(
    creds.bearer,
    `use oxyc pipeline ${verb}`,
    "an app's pipelines need Oxy staff access, in every environment — use `oxyc login`"
  );
  const { appId } = await staffOnly(() => resolveApp(creds, app));
  const base = `/api/customer-apps/${appId}/environments/${encodeURIComponent(env)}/pipelines`;
  return { base, env, creds };
}

/** What a `403` from the app lookup or a pipeline route means here. */
export const STAFF_ONLY_HINT =
  "`oxyc pipeline` needs Oxy staff access (a platform App Operator grant); an app's own admins can't use it yet.";

/**
 * Rethrow a BARE `403` (no body) with the cause this command has: it is staff
 * only. That is how the staff console's guards refuse (`isBareRefusal` in
 * `apps/resolve.ts`). A `403` that says why in its body, such as a route's
 * `non_production_refused` to staff who may not open staging, keeps its own
 * message. The message and exit code (4) stay as they were. Staff acting as a
 * tenant get the same bare `403` (`block_admin_while_acting`), so the remedy
 * names that case too.
 */
async function staffOnly<T>(fn: () => Promise<T>): Promise<T> {
  try {
    return await fn();
  } catch (err) {
    if (
      err instanceof CliError &&
      err.code === ExitCode.AUTH &&
      err.message.startsWith("403 ") &&
      !err.detail
    ) {
      throw new CliError(err.message, {
        code: err.code,
        hint: STAFF_ONLY_HINT,
        remedy:
          "staff in an assume session: end it first (`oxyc assume status`, `oxyc assume end`); " +
          "anyone else: ask Oxy staff to run it"
      });
    }
    throw err;
  }
}

async function call<T>(t: Target, method: string, path: string, body?: unknown): Promise<T> {
  const response = await request({
    target: t.creds.target,
    path: `${t.base}${path}`,
    method,
    body: body === undefined ? undefined : JSON.stringify(body),
    bearer: t.creds.bearer,
    headers: t.creds.headers
  });
  await staffOnly(async () => ensureOk(response, t.creds));
  const parsed = parseJson(response.body);
  if (parsed === undefined || parsed === null) {
    throw new CliError(`${method} ${t.base}${path} did not return JSON`, {
      code: ExitCode.FAILURE,
      hint: "the deployment may predate this route — `oxyc routes pipelines` lists what it mounts"
    });
  }
  return parsed as T;
}

const pipelinePath = (pipeline: string, verb = "") =>
  `/${encodeURIComponent(pipeline)}${verb ? `/${verb}` : ""}`;

// ── status ─────────────────────────────────────────────────────────────────

/** `2026-12-30T08:00:00.123Z` → `2026-12-30 08:00:00`. */
const when = (iso: string | null | undefined): string =>
  iso ? iso.replace("T", " ").replace(/(\.\d+)?(Z|[+-]\d\d:\d\d)$/, "") : NONE;

function runLine(run: PipelineRun): string {
  const started = run.startedAt
    ? `started ${when(run.startedAt)}`
    : `queued ${when(run.createdAt)}`;
  const finished = run.finishedAt ? `, finished ${when(run.finishedAt)}` : "";
  const at = run.currentResource && !run.finishedAt ? `, at ${run.currentResource}` : "";
  const rows = Object.values(run.rowsByTable).reduce((sum, n) => sum + n, 0);
  return (
    `${run.kind} ${run.status} (${run.trigger}) ${run.id}: ${started}${finished}${at}, ` +
    `${run.pagesDone} pages, ${rows} rows`
  );
}

/** `  page error: load_failed on issues, attempt 3, at 2026-12-31 10:00:00: …`. */
function pageErrorLine(e: PipelinePageError): string {
  const on = e.resource ? ` on ${e.resource}` : "";
  const attempt = e.attempt ? `, attempt ${e.attempt}` : "";
  const message = e.message ? `: ${e.message}` : "";
  return `  page error: ${e.code}${on}${attempt}, at ${when(e.at)}${message}`;
}

function scheduleLine(s: PipelineStatus["schedule"]): string {
  if (!s) return "none (runs only when asked)";
  const next = s.enabled ? `next ${when(s.nextRunAt)} UTC` : "disabled";
  const failed = s.lastError ? `; last fire failed: ${s.lastError}` : "";
  return `${s.cron} (${s.timezone}), ${next}${failed}`;
}

function resourceLine(r: PipelineResource): string {
  const cursor = r.cursor.present ? `cursor ${r.cursor.bytes} B` : "no cursor";
  const tables = r.tables.length > 0 ? r.tables.join(", ") : "no tables yet";
  return `  ${r.name} (${r.disposition}): ${cursor}, epoch ${r.epoch}, ${tables}, saved ${when(r.updatedAt)}`;
}

/** One pipeline, as a block of lines. */
export function renderStatus(p: PipelineStatus): string {
  const lines = [`${p.name}${p.source ? `  source ${p.source}` : ""}`];
  if (p.problem) lines.push(`  problem: ${p.problem}`);
  lines.push(`  state: ${p.running ? "running" : "idle"}`);
  for (const run of p.liveRuns) {
    lines.push(`  live: ${runLine(run)}`);
    if (run.lastPageError) lines.push(pageErrorLine(run.lastPageError));
  }
  lines.push(`  last run: ${p.lastRun ? runLine(p.lastRun) : NONE}`);
  if (p.lastRun?.errorCode || p.lastRun?.errorText) {
    lines.push(`  error: ${[p.lastRun.errorCode, p.lastRun.errorText].filter(Boolean).join(": ")}`);
  }
  if (p.lastRun?.lastPageError) lines.push(pageErrorLine(p.lastRun.lastPageError));
  lines.push(`  schedule: ${scheduleLine(p.schedule)}`);
  lines.push("  resources:");
  for (const r of p.resources) lines.push(resourceLine(r));
  if (p.resources.length === 0) lines.push(`  ${NONE}`);
  return lines.join("\n");
}

/** `oxyc pipeline status`: every pipeline of the app's environment, or one. */
export async function runPipelineStatus(
  ctx: Context,
  app: string,
  pipeline: string | undefined,
  opts: { appEnv?: string; json: boolean }
): Promise<void> {
  if (pipeline !== undefined) checkPipelineName(pipeline);
  const t = await target(ctx, "status", app, opts.appEnv);
  if (pipeline !== undefined) {
    const one = await call<PipelineStatus>(t, "GET", pipelinePath(pipeline));
    return write(opts.json ? JSON.stringify(one) : renderStatus(one));
  }
  const all = await call<{ environment: string; pipelines?: PipelineStatus[] }>(t, "GET", "");
  if (opts.json) return write(JSON.stringify(all));
  const pipelines = all.pipelines ?? [];
  if (pipelines.length === 0) {
    return note(`no pipelines: the ${t.env} environment's build declares none`);
  }
  write(pipelines.map(renderStatus).join("\n\n"));
}

// ── run ────────────────────────────────────────────────────────────────────

/** `oxyc pipeline run`: start an incremental run, or name the one already live. */
export async function runPipelineRun(
  ctx: Context,
  app: string,
  pipeline: string,
  opts: { appEnv?: string; json: boolean }
): Promise<void> {
  checkPipelineName(pipeline);
  const t = await target(ctx, "run", app, opts.appEnv);
  const accepted = await call<PipelineAccepted>(t, "POST", pipelinePath(pipeline, "run"));
  if (opts.json) return write(JSON.stringify(accepted));
  write(
    accepted.joined
      ? `already running: run ${accepted.runId} (no second run started)`
      : `started run ${accepted.runId}`
  );
}

// ── reset ──────────────────────────────────────────────────────────────────

/** What a reset will drop, on stderr: the prompt asks about it. */
function printResetPlan(t: Target, status: PipelineStatus): void {
  const tables = status.resources.flatMap((r) => r.tables);
  note(
    `Reset ${status.name} in ${t.env}: every resource's cursor and state is cleared, and ` +
      (tables.length > 0
        ? `these tables are dropped with their rows: ${tables.join(", ")}.`
        : "every table it has landed is dropped (none is recorded yet).")
  );
  if (status.running) {
    note("A run is queued or running: the reset waits for its page, then supersedes it.");
  }
}

/** `oxyc pipeline reset`: drop the pipeline's tables and state, after a prompt. */
export async function runPipelineReset(
  ctx: Context,
  app: string,
  pipeline: string,
  opts: { appEnv?: string; json: boolean }
): Promise<void> {
  checkPipelineName(pipeline);
  const t = await target(ctx, "reset", app, opts.appEnv);
  const status = await call<PipelineStatus>(t, "GET", pipelinePath(pipeline));
  printResetPlan(t, status);
  await confirm(`Reset ${pipeline}?`, {
    verb: "pipeline reset",
    why: `a reset drops every table of ${pipeline} in ${t.env}; the next run pulls everything again`,
    declined: "aborted; nothing was reset"
  });
  const accepted = await call<PipelineAccepted>(t, "POST", pipelinePath(pipeline, "reset"), {
    confirm: pipeline
  });
  write(opts.json ? JSON.stringify(accepted) : `reset queued: run ${accepted.runId}`);
}

// ── rewind ─────────────────────────────────────────────────────────────────

export interface RewindFlags {
  appEnv?: string;
  json: boolean;
  resources: string[];
  cursor?: string;
  clear?: boolean;
  force?: boolean;
}

/** `--cursor <json>` or `--clear`, exactly one, as the body's `to.cursor`. */
function rewindCursor(flags: RewindFlags): unknown {
  if (flags.clear && flags.cursor !== undefined) {
    throw usageError("pass --cursor or --clear, not both");
  }
  if (flags.clear) return null;
  if (flags.cursor === undefined) {
    throw usageError(
      "name where to rewind to: --cursor <json> or --clear",
      'e.g. --cursor \'{"since":"2026-12-01"}\' (the source\'s own cursor shape), or --clear to pull from the start'
    );
  }
  const parsed = parseJson(flags.cursor);
  if (parsed === undefined || parsed === null) {
    throw usageError(
      `--cursor ${JSON.stringify(flags.cursor)} is not JSON`,
      "pass the cursor as JSON (a quoted string is JSON too: --cursor '\"abc\"'); --clear clears it"
    );
  }
  return parsed;
}

/** `oxyc pipeline rewind`: move (or clear) resources' cursor for the next run. */
export async function runPipelineRewind(
  ctx: Context,
  app: string,
  pipeline: string,
  flags: RewindFlags
): Promise<void> {
  checkPipelineName(pipeline);
  const cursor = rewindCursor(flags);
  const t = await target(ctx, "rewind", app, flags.appEnv);
  const body = {
    ...(flags.resources.length > 0 ? { resources: flags.resources } : {}),
    to: { cursor },
    ...(flags.force ? { force: true } : {})
  };
  const accepted = await call<PipelineAccepted>(t, "POST", pipelinePath(pipeline, "rewind"), body);
  const which = flags.resources.length > 0 ? flags.resources.join(", ") : "every resource";
  write(
    flags.json
      ? JSON.stringify(accepted)
      : `rewind of ${which} queued: run ${accepted.runId} (the next run pulls from there)`
  );
}
