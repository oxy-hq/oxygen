/**
 * `oxyc oltp changes resync | interval | sync | status <app>` — staff's hands
 * on an app's OLTP change stream.
 *
 *   POST /api/customer-apps/{id}/oltp-changes/resync     {table?, environment}
 *   PUT  /api/customer-apps/{id}/oltp-changes/interval   {seconds: n | null}
 *   POST /api/customer-apps/{id}/oltp-changes/sync
 *   GET  /api/customer-apps/{id}/oltp-changes/status[?backlog=true]
 *
 * `resync` re-baselines an app's captured tables, and removes the holds that
 * resolves. The unshipped log rows of a held table are discarded (its new
 * baseline supersedes them): each is printed with its row count. A writer
 * held past the relay's ceiling is baselined whole, whichever table is named.
 * Staff only; audited on the server. Its exit codes: 8 without `--yes`,
 * nothing sent; 2 for an environment other than production, nothing sent; a
 * refusal exits by its status (409: the org's `oltp_changes` flag is off, or
 * a generation bump is re-stamping; 404: no capture, or a table not
 * captured).
 *
 * `interval` paces the app's org's production passes to at least `--seconds`
 * apart (0 to 86400), or back to the relay's own cadence with `--clear`: the
 * org is the app's, and the interval is the org's, for every app it has. One
 * of the two is required (exit 2, nothing sent). `sync` nudges the org's
 * production mark and queues a pass now, whatever the interval (409: the
 * flag is off). `status` prints the org's mark and the app's holds; only
 * `--backlog` reads the rows waiting in the org's store, which wakes a
 * suspended compute.
 */

import { parseJson, request } from "../api/request.js";
import { CUSTOMER_APPS_API, ensureOk, resolveApp, staffCreds } from "../apps/resolve.js";
import type { Context } from "../context/resolve.js";
import { table as renderTable } from "../ui/render.js";
import { refusal, usageError } from "../util/errors.js";

/** `oxy_custom_apps_data::oltp_changes::resync::ResyncReport`. */
export interface ResyncReport {
  writer: string;
  requested: string[];
  /** A table's name, or `""` for the writer's ceiling hold. */
  released: string[];
  discarded: { table: string; rows: number }[];
}

/** The report, as the human output prints it. */
export function renderResync(report: ResyncReport): string {
  const list = (items: string[]) => (items.length > 0 ? items.join(", ") : "none");
  const released = report.released.map((t) => t || "(the writer's ceiling hold)");
  const lines = [
    `writer ${report.writer}`,
    `requested a baseline of: ${list(report.requested)}`,
    `released holds: ${list(released)}`
  ];
  if (report.discarded.length === 0) {
    lines.push("discarded: no rows");
  } else {
    lines.push("discarded unshipped rows:");
    for (const d of report.discarded) lines.push(`    ${d.table}: ${d.rows}`);
  }
  return lines.join("\n");
}

/** Resync one table, or every captured table of `app`. Always needs `--yes`: discarded rows are gone. */
export async function runOltpChangesResync(
  ctx: Context,
  app: string,
  flags: { table?: string; env?: string; yes?: boolean; json?: boolean }
): Promise<void> {
  const environment = flags.env ?? "production";
  if (environment !== "production") {
    throw usageError(
      `--app-env ${environment} has no change stream`,
      "only production's store captures changes"
    );
  }
  const table = flags.table?.trim() || undefined;
  if (!flags.yes) {
    throw refusal("resync needs --yes", {
      detail:
        "the unshipped log rows of a held table are discarded, and a writer held past the " +
        "relay's ceiling loses every waiting row; a new baseline replaces them",
      remedy: `re-run with --yes: oxyc oltp changes resync ${app}${table ? ` --table ${table}` : ""} --yes`
    });
  }
  const creds = staffCreds(ctx);
  const { appId, label } = await resolveApp(creds, app);
  const response = await request({
    target: creds.target,
    path: `${CUSTOMER_APPS_API}/${appId}/oltp-changes/resync`,
    method: "POST",
    bearer: creds.bearer,
    headers: creds.headers,
    body: JSON.stringify({ table, environment })
  });
  ensureOk(response, creds);
  const report = parseJson(response.body) as ResyncReport;
  if (flags.json) {
    process.stdout.write(`${JSON.stringify(report, null, 2)}\n`);
    return;
  }
  process.stdout.write(`${label}\n${renderResync(report)}\n`);
}

/** The longest interval the server takes: a day. */
export const MAX_INTERVAL_SECONDS = 86_400;

/** `admin::apps::oltp_changes::IntervalSet`. */
export interface IntervalSet {
  orgId: string;
  seconds: number | null;
}

/** `--seconds <n>` or `--clear`, exactly one, as the body's `seconds`. */
export function intervalSeconds(flags: { seconds?: string; clear?: boolean }): number | null {
  if (flags.clear && flags.seconds !== undefined) {
    throw usageError("--seconds and --clear together", "pass one: --seconds <n> or --clear");
  }
  if (flags.clear) return null;
  if (flags.seconds === undefined) {
    throw usageError(
      "interval needs --seconds <n> or --clear",
      "--clear goes back to the relay's own cadence"
    );
  }
  const text = flags.seconds.trim();
  const seconds = Number(text);
  if (!/^\d+$/.test(text) || seconds > MAX_INTERVAL_SECONDS) {
    throw usageError(
      `--seconds ${flags.seconds} is not a whole number of seconds from 0 to ${MAX_INTERVAL_SECONDS}`
    );
  }
  return seconds;
}

/** Pace the app's org's production passes, or clear the pace. */
export async function runOltpChangesInterval(
  ctx: Context,
  app: string,
  flags: { seconds?: string; clear?: boolean; json?: boolean }
): Promise<void> {
  const seconds = intervalSeconds(flags);
  const creds = staffCreds(ctx);
  const { appId, label } = await resolveApp(creds, app);
  const response = await request({
    target: creds.target,
    path: `${CUSTOMER_APPS_API}/${appId}/oltp-changes/interval`,
    method: "PUT",
    bearer: creds.bearer,
    headers: creds.headers,
    body: JSON.stringify({ seconds })
  });
  ensureOk(response, creds);
  const set = parseJson(response.body) as IntervalSet;
  if (flags.json) {
    process.stdout.write(`${JSON.stringify(set, null, 2)}\n`);
    return;
  }
  const pace =
    set.seconds === null ? "the relay's own cadence" : `at least ${set.seconds}s between passes`;
  process.stdout.write(`${label}\norg ${set.orgId}: ${pace}\n`);
}

/** `admin::apps::oltp_changes::SyncQueued`. */
export interface SyncQueued {
  queued: boolean;
}

/** Nudge the app's org's production mark and queue a pass now. */
export async function runOltpChangesSync(
  ctx: Context,
  app: string,
  flags: { json?: boolean }
): Promise<void> {
  const creds = staffCreds(ctx);
  const { appId, label } = await resolveApp(creds, app);
  const response = await request({
    target: creds.target,
    path: `${CUSTOMER_APPS_API}/${appId}/oltp-changes/sync`,
    method: "POST",
    bearer: creds.bearer,
    headers: creds.headers
  });
  ensureOk(response, creds);
  const sync = parseJson(response.body) as SyncQueued;
  if (flags.json) {
    process.stdout.write(`${JSON.stringify(sync, null, 2)}\n`);
    return;
  }
  const said = sync.queued
    ? "a relay pass is queued"
    : "no pass queued: the org has no app to queue it under";
  process.stdout.write(`${label}\n${said}\n`);
}

/** `oxy_custom_apps_data::oltp_changes::status::Status`. */
export interface ChangesStatus {
  mark: {
    nudgedAt: string | null;
    drainStartedAt: string | null;
    pendingSince: string | null;
    failures: number;
    retryAfter: string | null;
    minIntervalSecs: number | null;
  } | null;
  /** `table` is null for a hold on the writer's whole stream. */
  holds: { table: string | null; reason: string; since: string }[];
  /** Rows waiting by table; null unless `--backlog`. */
  backlog: Record<string, number> | null;
}

/** The status, as the human output prints it. */
export function renderStatus(status: ChangesStatus): string {
  const at = (t: string | null, none: string) => t ?? none;
  const lines: string[] = [];
  const mark = status.mark;
  if (mark === null) {
    lines.push("mark: none (never nudged, no interval set)");
  } else {
    lines.push(
      `interval: ${mark.minIntervalSecs === null ? "relay default" : `${mark.minIntervalSecs}s`}`,
      `last change: ${at(mark.nudgedAt, "never")}`,
      `last drain began: ${at(mark.drainStartedAt, "never")}`,
      `waiting since: ${at(mark.pendingSince, "nothing waiting")}`,
      `failures: ${mark.failures}${mark.retryAfter ? ` (retry after ${mark.retryAfter})` : ""}`
    );
  }
  if (status.holds.length === 0) {
    lines.push("holds: none");
  } else {
    lines.push(
      "holds:",
      renderTable(status.holds, [
        { header: "table", value: (h) => h.table ?? "(the whole writer)" },
        { header: "reason", value: (h) => h.reason },
        { header: "since", value: (h) => h.since }
      ])
    );
  }
  if (status.backlog !== null) {
    const rows = Object.entries(status.backlog).map(([table, count]) => ({ table, count }));
    if (rows.length === 0) {
      lines.push("backlog: nothing waiting");
    } else {
      lines.push(
        "backlog:",
        renderTable(rows, [
          { header: "table", value: (r) => r.table },
          { header: "rows", value: (r) => String(r.count), align: "right" }
        ])
      );
    }
  }
  return lines.join("\n");
}

/** The app's change stream: its org's mark, its holds and, asked, its backlog. */
export async function runOltpChangesStatus(
  ctx: Context,
  app: string,
  flags: { backlog?: boolean; json?: boolean }
): Promise<void> {
  const creds = staffCreds(ctx);
  const { appId, label } = await resolveApp(creds, app);
  const query = flags.backlog ? "?backlog=true" : "";
  const response = await request({
    target: creds.target,
    path: `${CUSTOMER_APPS_API}/${appId}/oltp-changes/status${query}`,
    method: "GET",
    bearer: creds.bearer,
    headers: creds.headers
  });
  ensureOk(response, creds);
  const status = parseJson(response.body) as ChangesStatus;
  if (flags.json) {
    process.stdout.write(`${JSON.stringify(status, null, 2)}\n`);
    return;
  }
  process.stdout.write(`${label}\n${renderStatus(status)}\n`);
}
