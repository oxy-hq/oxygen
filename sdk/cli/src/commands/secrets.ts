/**
 * `oxyc secrets copy <NAME> --from <org|workspace> --to <org|workspace> -r <why>`:
 * copy a workspace secret to another workspace BY REFERENCE.
 *
 * A thin client over `POST /api/admin/secrets/copy`. The server opens the source's
 * value and seals it for the destination in one transaction, so this process never
 * holds it: there is no flag that takes a value, no code path that reads one, and
 * the response (which has none) is all it prints. That is the point. The by-hand
 * route (two assume sessions, which cannot be live at once, and the plaintext in a
 * terminal in between) is something an AI agent may not do at all.
 *
 * STAFF ONLY, as the route is: the caller needs staff standing over both orgs (what
 * `oxyc assume start` needs). This command starts and ends no session; acting as an
 * org closes the staff console, so a live session answers 403 here (`oxyc assume
 * end` first).
 */

import { parseJson, request } from "../api/request.js";
import type { Context } from "../context/resolve.js";
import { out } from "../ui/tty.js";
import { CliError, ExitCode, exitCodeForStatus, usageError } from "../util/errors.js";
import { resolveOrgId } from "./assume.js";

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;

/** What the route answers: the destination row's identity and what happened. */
export interface CopyResult {
  id: string;
  name: string;
  workspace_id: string;
  outcome: "created" | "replaced";
}

export interface CopyFlags {
  from: string | undefined;
  to: string | undefined;
  reason: string | undefined;
  overwrite?: boolean;
  json?: boolean;
}

/** Rows from a list body: a bare array, or under one of the usual keys. */
function rowsOf(body: unknown): Record<string, unknown>[] {
  if (Array.isArray(body)) return body as Record<string, unknown>[];
  for (const key of ["items", "workspaces", "data", "results"]) {
    const nested = (body as Record<string, unknown> | undefined)?.[key];
    if (Array.isArray(nested)) return nested as Record<string, unknown>[];
  }
  return [];
}

/**
 * One side of the copy as a workspace id: a UUID is the workspace itself, anything
 * else is an org (slug or `https://<slug>.…` URL) and means its workspace. An org
 * holds exactly one, and a second would be ambiguous, so it asks for the UUID.
 */
export async function resolveWorkspaceId(
  ctx: Context,
  side: string,
  flag: string
): Promise<string> {
  const raw = side.trim();
  if (UUID.test(raw)) return raw.toLowerCase();
  const orgId = await resolveOrgId(ctx, raw);
  const response = await request({
    target: ctx.target(),
    path: `/api/admin/workspaces-meta?org_id=${encodeURIComponent(orgId)}&page_size=200`,
    method: "GET",
    bearer: await ctx.bearer()
  });
  if (response.status < 200 || response.status >= 300) {
    throw new CliError(`could not list the workspaces of ${raw} (${response.status})`, {
      code: exitCodeForStatus(response.status),
      remedy: response.status === 401 ? "oxyc login --env <env>" : undefined
    });
  }
  const ids = rowsOf(parseJson(response.body))
    .map((row) => row.id)
    .filter((id): id is string => typeof id === "string");
  if (ids.length === 0) {
    throw new CliError(`${flag} ${raw} has no workspace`, {
      code: ExitCode.NOT_FOUND,
      remedy:
        "an org has a workspace once its GitHub repository is connected; or pass a workspace UUID"
    });
  }
  if (ids.length > 1) {
    throw usageError(
      `${flag} ${raw} has ${ids.length} workspaces`,
      `pass the workspace UUID: ${ids.join(", ")}`
    );
  }
  return ids[0] as string;
}

/** The server's refusal, as the exit code that says what to do next. */
function copyError(status: number, body: string, name: string): CliError {
  const said = (parseJson(body) as { error?: unknown } | undefined)?.error;
  const detail = typeof said === "string" ? said : undefined;
  if (status === 409) {
    // REFUSED (8): the operation would have overwritten something, the code
    // `ExitCode.REFUSED` is documented for.
    return new CliError(`${name} already exists in the destination workspace (409)`, {
      code: ExitCode.REFUSED,
      detail,
      remedy: "pass --overwrite to replace its value"
    });
  }
  if (status === 403) {
    return new CliError("not allowed to copy a secret between these workspaces (403)", {
      code: ExitCode.AUTH,
      detail:
        "staff only: it needs the standing `oxyc assume start` needs over BOTH orgs. " +
        "A live assume-role session also refuses it, because acting closes the staff console.",
      remedy: "oxyc assume end --all, then retry"
    });
  }
  return new CliError(`could not copy ${name} (${status})`, {
    code: exitCodeForStatus(status),
    detail,
    remedy: status === 401 ? "oxyc login --env <env>" : undefined
  });
}

export async function runSecretsCopy(ctx: Context, name: string, flags: CopyFlags): Promise<void> {
  const secret = name.trim();
  if (!secret) throw usageError("name the secret to copy: oxyc secrets copy <NAME> ...");
  if (!flags.from) throw usageError("--from <org-slug|workspace-uuid> is required");
  if (!flags.to) throw usageError("--to <org-slug|workspace-uuid> is required");
  const reason = (flags.reason ?? "").trim();
  if (!reason) {
    throw new CliError("--reason must not be empty", {
      code: ExitCode.USAGE,
      detail: "it is recorded in the audit log of both workspaces"
    });
  }

  const from = await resolveWorkspaceId(ctx, flags.from, "--from");
  const to = await resolveWorkspaceId(ctx, flags.to, "--to");
  const response = await request({
    target: ctx.target(),
    path: "/api/admin/secrets/copy",
    method: "POST",
    bearer: await ctx.bearer(),
    headers: { "content-type": "application/json" },
    body: JSON.stringify({
      from_workspace_id: from,
      to_workspace_id: to,
      name: secret,
      reason,
      overwrite: Boolean(flags.overwrite)
    })
  });
  if (response.status < 200 || response.status >= 300) {
    throw copyError(response.status, response.body, secret);
  }
  const result = parseJson(response.body) as CopyResult;
  if (flags.json) {
    process.stdout.write(`${JSON.stringify(result, null, 2)}\n`);
    return;
  }
  const verb = result.outcome === "replaced" ? "Replaced" : "Copied";
  process.stdout.write(
    `${out.green(`${verb} ${result.name} in workspace ${result.workspace_id}.`)}\n`
  );
}
