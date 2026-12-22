/**
 * `oxyc apps pause | resume | pauses | failures` — the operator's switch for an
 * app's Oxy Functions, and the fleet's grouped function failures.
 *
 *   PUT /api/customer-apps/{id}/functions-access                 {paused, reason?, until?}
 *   PUT /api/customer-apps/{id}/functions-access/{function}      {paused, scope?, reason?, until?}
 *   GET /api/customer-apps/{id}/functions-access                 → {paused, pause, functions}
 *   GET /api/customer-apps/function-failures/summary?since=&until=&org_id=&app_id=
 *   POST /api/admin/internal-jobs/org-pauses/{org_id}/discard     → {apps, discarded}
 *
 * A pause of the app (or of a function) holds its queued runs: they wait and
 * start on `resume`. `resume --discard-queued` drops what the app pause held
 * instead. The org's switch is the `pause_app_functions` flag (`oxyc flags
 * rules`); `discard-held <org>` drops what it holds, before the flag is turned
 * off for the org.
 *
 * `<app>` resolves as every `apps` verb does (`openApp`). A pause is NOT a
 * delete: it holds new starts (503 `FunctionsPaused`, nothing runs) and
 * `resume` opens the door again. `--for` sets an `until` after which the pause
 * no longer holds on its own.
 *
 * The clock is read in one place (`now`) so a test can pin it.
 */

import { type ApiResponse, errorForResponse, parseJson, request } from "../api/request.js";
import type { Context } from "../context/resolve.js";
import * as log from "../ui/log.js";
import { table } from "../ui/render.js";
import { CliError, ExitCode, usageError } from "../util/errors.js";
import { printJson, when } from "./apps.js";
import {
  type AppRow,
  appLabel,
  type Conn,
  CUSTOMER_APPS,
  connect,
  getJson,
  listAllApps,
  openApp,
  requireAppRef
} from "./apps-client.js";

/** One pause entry — the server's `FunctionPause`. */
export interface PauseEntry {
  scope: "all" | "schedule";
  reason: string;
  by: string | null;
  at: string;
  until: string | null;
}

/** `GET …/functions-access`. */
export interface FunctionsAccess {
  paused: boolean;
  pause: PauseEntry | null;
  functions: Record<string, PauseEntry>;
  /** After a resume with `discardQueued`: the queued runs dropped. */
  discarded?: number;
}

/** One row of the grouped fleet failures. */
export interface FailureGroup {
  org_slug: string;
  app_slug: string;
  function_name: string;
  failures: number;
  last_failed_at: string;
  kinds: string[];
  sample_error: string | null;
  functions_paused: boolean;
  function_paused: boolean;
}

export interface FailureSummary {
  since: string;
  until: string;
  groups: FailureGroup[];
  total_failures: number;
  truncated: boolean;
}

const NONE = "—";
const MINUTE_MS = 60_000;
const DAY_MS = 86_400_000;
const MAX_SINCE_MS = 7 * DAY_MS;
const MAX_REASON = 500;
const FUNCTION_NAME_RE = /^[a-z][a-z0-9-]{0,63}$/;

/** The one read of the clock. Tests pin it with fake timers. */
function now(): number {
  return Date.now();
}

/**
 * `30m`, `2h`, `1d` → milliseconds. A bare number is refused: a unit suffix
 * removes the "is that seconds?" ambiguity. (`api/cache.ts`'s parser has no
 * days and names `--cache` in its error, so this one is its own.)
 */
export function parseSpan(flag: string, value: string): number {
  const match = /^(\d+)(m|h|d)$/.exec(value.trim());
  const amount = match ? Number(match[1]) : 0;
  if (!match || amount <= 0) {
    throw usageError(`invalid ${flag} '${value}'`, "use a duration like 30m, 2h or 1d");
  }
  return amount * (match[2] === "m" ? MINUTE_MS : match[2] === "h" ? 60 * MINUTE_MS : DAY_MS);
}

// ── wire ───────────────────────────────────────────────────────────────────

function accessPath(app: AppRow, fn?: string): string {
  const base = `${CUSTOMER_APPS}/${app.id}/functions-access`;
  return fn === undefined ? base : `${base}/${encodeURIComponent(fn)}`;
}

async function put(conn: Conn, path: string, body: unknown): Promise<FunctionsAccess> {
  const response: ApiResponse = await request({
    target: conn.target,
    path,
    method: "PUT",
    body: JSON.stringify(body),
    bearer: conn.bearer,
    headers: conn.headers
  });
  if (response.status < 200 || response.status >= 300) throw errorForResponse(response);
  const parsed = parseJson(response.body) as Partial<FunctionsAccess> | undefined;
  if (!parsed || typeof parsed.paused !== "boolean") {
    throw new CliError(`PUT ${path} did not return the pause state`, { code: ExitCode.FAILURE });
  }
  return {
    paused: parsed.paused,
    pause: parsed.pause ?? null,
    functions: parsed.functions ?? {},
    ...(typeof parsed.discarded === "number" ? { discarded: parsed.discarded } : {})
  };
}

function checkFunctionName(name: string): void {
  if (!FUNCTION_NAME_RE.test(name)) {
    throw usageError(
      `"${name}" is not a function name`,
      "lowercase letters, digits and dashes, starting with a letter (at most 64)"
    );
  }
}

// ── output ─────────────────────────────────────────────────────────────────

function entryText(entry: PauseEntry): string {
  const bits = [entry.reason ? `"${entry.reason}"` : "no reason given"];
  if (entry.by) bits.push(`by ${entry.by}`);
  bits.push(`since ${when(entry.at)}`);
  if (entry.until) bits.push(`until ${when(entry.until)}`);
  return bits.join(", ");
}

function printAccess(app: AppRow, state: FunctionsAccess): void {
  const label = appLabel(app);
  const appLine = state.paused
    ? `${label}: functions PAUSED${state.pause ? ` — ${entryText(state.pause)}` : " (no note recorded)"}`
    : `${label}: functions running`;
  const names = Object.keys(state.functions).sort();
  const lines = [appLine];
  if (names.length === 0) {
    lines.push("no function is paused on its own");
  } else {
    const rows = names.map((name) => ({ name, entry: state.functions[name] as PauseEntry }));
    lines.push(
      table(rows, [
        { header: "FUNCTION", value: (r) => r.name },
        { header: "SCOPE", value: (r) => r.entry.scope },
        { header: "REASON", value: (r) => r.entry.reason || NONE },
        { header: "BY", value: (r) => r.entry.by ?? NONE },
        { header: "SINCE", value: (r) => when(r.entry.at) },
        { header: "UNTIL", value: (r) => when(r.entry.until) }
      ])
    );
  }
  process.stdout.write(`${lines.join("\n")}\n`);
}

// ── pause / resume / pauses ────────────────────────────────────────────────

export interface PauseFlags {
  reason?: string;
  function?: string;
  scheduleOnly?: boolean;
  for?: string;
  json?: boolean;
}

/** The checks before anything is sent; returns the trimmed reason, when there is one. */
function checkPauseFlags(app: string, flags: PauseFlags): string | undefined {
  requireAppRef(app);
  if (flags.scheduleOnly && flags.function === undefined) {
    throw usageError("--schedule-only needs --function", "it holds one function's cron fires only");
  }
  if (flags.function !== undefined) checkFunctionName(flags.function);
  const reason = flags.reason?.trim();
  if (flags.function !== undefined && !reason) {
    throw usageError("--reason is required to pause a function", "say why, for the audit log");
  }
  if (reason && reason.length > MAX_REASON) {
    throw usageError(`--reason is ${reason.length} characters`, `at most ${MAX_REASON}`);
  }
  return reason;
}

function pauseBody(
  flags: PauseFlags,
  reason: string | undefined,
  until: string | undefined
): Record<string, unknown> {
  const body: Record<string, unknown> = { paused: true };
  if (flags.function !== undefined) body.scope = flags.scheduleOnly ? "schedule" : "all";
  if (reason) body.reason = reason;
  if (until) body.until = until;
  return body;
}

export async function runAppsPause(ctx: Context, app: string, flags: PauseFlags): Promise<void> {
  const reason = checkPauseFlags(app, flags);
  const until =
    flags.for === undefined
      ? undefined
      : new Date(now() + parseSpan("--for", flags.for)).toISOString();
  const body = pauseBody(flags, reason, until);

  const { conn, row } = await openApp(ctx, app);
  const state = await put(conn, accessPath(row, flags.function), body);
  if (flags.json) return printJson(state);
  const what =
    flags.function === undefined
      ? "all functions"
      : `${flags.function}${flags.scheduleOnly ? " (schedule only)" : ""}`;
  const ending = until ? ` until ${when(until)}` : "";
  process.stdout.write(`Paused ${what} of ${appLabel(row)}${ending}.\n`);
}

export async function runAppsResume(
  ctx: Context,
  app: string,
  flags: { function?: string; discardQueued?: boolean; json?: boolean }
): Promise<void> {
  requireAppRef(app);
  if (flags.function !== undefined) checkFunctionName(flags.function);
  if (flags.discardQueued && flags.function !== undefined) {
    throw usageError(
      "--discard-queued resumes the whole app",
      "a function pause's held runs start when it is resumed; drop --function"
    );
  }
  const { conn, row } = await openApp(ctx, app);
  const body = flags.discardQueued ? { paused: false, discardQueued: true } : { paused: false };
  const state = await put(conn, accessPath(row, flags.function), body);
  if (flags.json) return printJson(state);
  const what = flags.function ?? "all functions";
  const dropped =
    state.discarded === undefined
      ? ""
      : `; discarded ${state.discarded} queued run${state.discarded === 1 ? "" : "s"}`;
  process.stdout.write(`Resumed ${what} of ${appLabel(row)}${dropped}.\n`);
}

/** `POST …/org-pauses/{org_id}/discard`. */
export interface OrgDiscard {
  apps: number;
  discarded: number;
}

const UUID_RE = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/** An org's id: given as one, or found from its slug among the apps the caller sees. */
async function orgIdOf(conn: Conn, org: string): Promise<string> {
  if (UUID_RE.test(org)) return org;
  const { rows } = await listAllApps<AppRow>(conn, CUSTOMER_APPS);
  const match = rows.find((r) => r.org_slug === org);
  if (!match) {
    throw new CliError(`no org "${org}" with apps visible to you`, { code: ExitCode.NOT_FOUND });
  }
  return match.org_id;
}

/**
 * Drop the queued runs the org's functions kill switch (`pause_app_functions`)
 * holds, while it holds them. Platform staff only. The flag stays as it is: turn
 * it off for the org afterwards (`oxyc flags rules pause_app_functions
 * --remove-org <org>`), and only what queues from then on starts.
 */
export async function runAppsDiscardHeld(
  ctx: Context,
  org: string,
  flags: { json?: boolean }
): Promise<void> {
  if (!org.trim()) throw usageError("name the org", "oxyc apps discard-held acme");
  const conn = connect(ctx);
  const orgId = await orgIdOf(conn, org.trim());
  const path = `/api/admin/internal-jobs/org-pauses/${encodeURIComponent(orgId)}/discard`;
  const response: ApiResponse = await request({
    target: conn.target,
    path,
    method: "POST",
    bearer: conn.bearer,
    headers: conn.headers
  });
  if (response.status < 200 || response.status >= 300) throw errorForResponse(response);
  const done = parseJson(response.body) as Partial<OrgDiscard> | undefined;
  if (!done || typeof done.discarded !== "number") {
    throw new CliError(`POST ${path} did not say what it discarded`, { code: ExitCode.FAILURE });
  }
  if (flags.json) return printJson(done);
  const runs = `${done.discarded} queued run${done.discarded === 1 ? "" : "s"}`;
  process.stdout.write(
    `Discarded ${runs} that pause_app_functions held for ${org} (${done.apps ?? 0} app${done.apps === 1 ? "" : "s"}). The org is still paused.\n`
  );
}

export async function runAppsPauses(ctx: Context, app: string, json: boolean): Promise<void> {
  const { conn, row } = await openApp(ctx, app);
  const path = accessPath(row);
  const state = await getJson<Partial<FunctionsAccess>>(conn, path);
  if (typeof state.paused !== "boolean") {
    throw new CliError(`GET ${path} did not return the pause state`, { code: ExitCode.FAILURE });
  }
  if (json) return printJson(state);
  const { paused, pause = null, functions = {} } = state;
  printAccess(row, { paused, pause, functions });
}

// ── failures ───────────────────────────────────────────────────────────────

/** The first non-empty line of an error text, cut to fit a table cell. */
function firstLine(text: string | null | undefined): string {
  const line = (text ?? "").split(/\r?\n/).find((l) => l.trim() !== "");
  if (!line) return NONE;
  const trimmed = line.trim();
  return trimmed.length > 80 ? `${trimmed.slice(0, 79)}…` : trimmed;
}

function pausedMark(g: FailureGroup): string {
  if (g.functions_paused) return "app paused";
  return g.function_paused ? "paused" : "";
}

export interface FailuresFlags {
  org?: string;
  app?: string;
  since?: string;
  json?: boolean;
}

/** Which connection the read uses, and the `app_id` / `org_id` that narrow it. */
async function resolveFailuresScope(
  ctx: Context,
  flags: FailuresFlags,
  params: URLSearchParams
): Promise<Conn> {
  if (flags.app !== undefined) {
    const opened = await openApp(ctx, flags.app);
    if (flags.org && opened.row.org_slug !== flags.org) {
      throw usageError(
        `${appLabel(opened.row)} is not in org "${flags.org}"`,
        "drop --org or --app"
      );
    }
    params.set("app_id", opened.row.id);
    return opened.conn;
  }
  const conn = connect(ctx);
  if (flags.org) {
    const { rows } = await listAllApps<AppRow>(conn, CUSTOMER_APPS);
    const match = rows.find((r) => r.org_slug === flags.org);
    if (!match) {
      throw new CliError(`no org "${flags.org}" with apps visible to you`, {
        code: ExitCode.NOT_FOUND
      });
    }
    params.set("org_id", match.org_id);
  }
  return conn;
}

function printFailures(summary: Partial<FailureSummary>, groups: FailureGroup[], since: string) {
  const total = summary.total_failures ?? groups.reduce((n, g) => n + g.failures, 0);
  if (groups.length === 0) {
    log.info(`no function failures since ${when(summary.since ?? since)}`);
    return;
  }
  process.stdout.write(
    `${table(groups, [
      { header: "FAILURES", value: (g) => String(g.failures), align: "right" },
      { header: "APP", value: (g) => `${g.org_slug}/${g.app_slug}` },
      { header: "FUNCTION", value: (g) => g.function_name },
      { header: "LAST FAILED", value: (g) => when(g.last_failed_at) },
      { header: "KINDS", value: (g) => (g.kinds ?? []).join(", ") || NONE },
      { header: "PAUSED", value: pausedMark },
      { header: "SAMPLE ERROR", value: (g) => firstLine(g.sample_error) }
    ])}\n`
  );
  const plural = (n: number, noun: string) => `${n} ${noun}${n === 1 ? "" : "s"}`;
  log.info(
    `${plural(total, "failure")} across ${plural(groups.length, "function")} since ${when(summary.since)}`
  );
  if (summary.truncated) {
    log.warn("more than 200 groups exist — the list is TRUNCATED; narrow it with --org or --app");
  }
}

export async function runAppsFailures(ctx: Context, flags: FailuresFlags): Promise<void> {
  const sinceMs = flags.since === undefined ? DAY_MS : parseSpan("--since", flags.since);
  if (sinceMs > MAX_SINCE_MS) {
    throw usageError(`--since ${flags.since} is more than 7 days`, "the server reads at most 7d");
  }
  if (flags.app !== undefined) requireAppRef(flags.app);

  const params = new URLSearchParams({ since: new Date(now() - sinceMs).toISOString() });
  const conn = await resolveFailuresScope(ctx, flags, params);

  const path = `${CUSTOMER_APPS}/function-failures/summary?${params.toString()}`;
  const summary = await getJson<Partial<FailureSummary>>(conn, path);
  if (!Array.isArray(summary.groups)) {
    throw new CliError(`GET ${path} did not return a failure summary`, { code: ExitCode.FAILURE });
  }
  if (flags.json) return printJson(summary);
  printFailures(summary, summary.groups, params.get("since") ?? "");
}
