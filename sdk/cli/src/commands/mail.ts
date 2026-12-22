/**
 * `oxyc mail` — an app's inbound mail address and the messages held for it:
 * `address`, `deliver --file`, `held`, `release`, `discard --yes`.
 *
 * `/api/customer-apps/{id}/mail` and its `held` routes, each with
 * `?environment=` (omitted for production), on the staff mount a sandbox agent
 * token also reaches, in its own sandbox only — the admission `fn run` has.
 *
 * `deliver` is a TEST delivery: the platform runs the whole pipeline on a raw
 * message you hand it, with every receiver verdict `not_checked` and
 * `test: true` on what the function sees. It is refused for production, here
 * before any request and by the server (`409 production_refused`): production
 * mail comes from a real address, never from a file.
 *
 * What `deliver` and `release` answer is the pipeline's outcome. `delivered`
 * and `held` are the pipeline working as designed and exit 0; the rest map onto
 * the exit-code contract by what the caller should do next (`no_such_address`
 * 5: stop; `unreadable` 6: the message is wrong; `paused` 7: retry later).
 */

import { readFileSync, statSync } from "node:fs";
import { parseJson, request } from "../api/request.js";
import { isProduction, parseAppEnv } from "../apps/environment.js";
import { ensureOk, resolveApp, staffCreds } from "../apps/resolve.js";
import { requireOwnSandbox } from "../apps/sandbox-token.js";
import { isSandboxAgentToken } from "../auth/token-kind.js";
import type { Context } from "../context/resolve.js";
import { CliError, ExitCode, type ExitCodeValue, usageError } from "../util/errors.js";

/** The largest message `deliver` sends: the route's own limit. */
export const MAIL_MAX_BYTES = 30 * 1024 * 1024;

/** `GET …/mail`. */
export interface MailAddressView {
  address: string | null;
  function: string | null;
  allow_from: string[];
}

/** What `deliver` and `release` answer: `id` is null for an outcome that stored nothing. */
export interface MailOutcome {
  id: string | null;
  outcome: string;
  reason?: string;
  run_id?: string;
}

/** One held message's `meta.json`, as the server lists it (snake_case, like every mail route). */
export interface HeldMail {
  id: string;
  from: string | null;
  from_name: string | null;
  subject: string;
  received_at: string;
  reason: string;
  to: string;
  test: boolean;
  size: number;
  attachment_count: number;
}

interface Target {
  appId: string;
  query: string;
  creds: ReturnType<typeof staffCreds>;
}

const outcomeExit: Record<string, ExitCodeValue> = {
  no_such_address: ExitCode.NOT_FOUND,
  unreadable: ExitCode.REQUEST,
  paused: ExitCode.UNAVAILABLE
};

const write = (text: string): void => {
  process.stdout.write(`${text}\n`);
};
const note = (text: string): void => {
  process.stderr.write(`${text}\n`);
};

/** Credentials, the sandbox admission, and the app id: everything before the first mail request. */
async function target(ctx: Context, verb: string, app: string, appEnv?: string): Promise<Target> {
  const env = appEnv === undefined ? undefined : parseAppEnv(appEnv);
  const creds = staffCreds(ctx);
  if (isSandboxAgentToken(creds.bearer)) requireOwnSandbox(`oxyc mail ${verb}`, env);
  const { appId } = await resolveApp(creds, app);
  const query = env === undefined ? "" : `?environment=${encodeURIComponent(env)}`;
  return { appId, query, creds };
}

async function call<T>(
  t: Target,
  method: string,
  path: string,
  opts: { body?: Uint8Array; headers?: Record<string, string> } = {}
): Promise<T | undefined> {
  const response = await request({
    target: t.creds.target,
    path: `/api/customer-apps/${t.appId}/mail${path}${t.query}`,
    method,
    body: opts.body,
    bearer: t.creds.bearer,
    headers: { ...t.creds.headers, ...opts.headers }
  });
  ensureOk(response, t.creds);
  return parseJson(response.body) as T | undefined;
}

/** `oxyc mail address`: where mail for this app and environment goes. */
export async function runMailAddress(
  ctx: Context,
  app: string,
  opts: { appEnv?: string; json: boolean }
): Promise<void> {
  const t = await target(ctx, "address", app, opts.appEnv);
  const view = (await call<MailAddressView>(t, "GET", "")) ?? {
    address: null,
    function: null,
    allow_from: []
  };
  if (opts.json) return write(JSON.stringify(view));
  if (view.address) return write(view.address);
  note(
    view.function
      ? "no mail address here: this deployment has no mail domain (oxyc mail deliver still works)"
      : "no mail address here: no function of this build declares `mail`"
  );
}

/** Print an outcome; throw for one that is not a delivery or a hold. */
function report(result: MailOutcome | undefined, json: boolean): void {
  const outcome = result?.outcome ?? "unknown";
  if (json) write(JSON.stringify(result ?? {}));
  else if (outcome === "delivered") write(`delivered, run ${result?.run_id ?? "?"}`);
  else write(result?.reason ? `${outcome}: ${result.reason}` : outcome);
  if (outcome === "delivered" || outcome === "held") return;
  throw new CliError(`mail ${outcome}${result?.reason ? `: ${result.reason}` : ""}`, {
    code: outcomeExit[outcome] ?? ExitCode.FAILURE
  });
}

function readMessage(file: string): Uint8Array {
  let size: number;
  try {
    size = statSync(file).size;
  } catch {
    throw usageError(`cannot read ${file}`, "--file names a raw message (.eml)");
  }
  if (size > MAIL_MAX_BYTES) {
    throw usageError(
      `${file} is ${size} bytes: a message over 30 MiB is refused`,
      "the platform takes at most 30 MiB (30 MiB = 31457280 bytes) in one message"
    );
  }
  return readFileSync(file);
}

/** `oxyc mail deliver`: a test delivery of one raw message, outside production. */
export async function runMailDeliver(
  ctx: Context,
  app: string,
  opts: { file: string; appEnv?: string; json: boolean }
): Promise<void> {
  if (isProduction(opts.appEnv)) {
    throw usageError(
      "mail deliver is a test delivery and is refused for production",
      "name a staging or dev-<handle> environment with --app-env; production mail arrives at the app's real address, never from a file"
    );
  }
  const message = readMessage(opts.file);
  const t = await target(ctx, "deliver", app, opts.appEnv);
  const result = await call<MailOutcome>(t, "POST", "", {
    body: message,
    headers: { "Content-Type": "message/rfc822" }
  });
  report(result, opts.json);
}

/** `oxyc mail held`: the messages held back for this app and environment. */
export async function runMailHeld(
  ctx: Context,
  app: string,
  opts: { appEnv?: string; json: boolean }
): Promise<void> {
  const t = await target(ctx, "held", app, opts.appEnv);
  const rows = (await call<HeldMail[]>(t, "GET", "/held")) ?? [];
  if (opts.json) return write(JSON.stringify(rows));
  if (rows.length === 0) return note("no held mail");
  for (const row of rows) {
    const from = row.from_name ? `${row.from_name} <${row.from}>` : (row.from ?? "?");
    write([row.id, row.received_at, row.reason, from, row.subject].join("  "));
  }
}

/** `oxyc mail release`: deliver one held message as it would have been. */
export async function runMailRelease(
  ctx: Context,
  app: string,
  id: string,
  opts: { appEnv?: string; json: boolean }
): Promise<void> {
  const t = await target(ctx, "release", app, opts.appEnv);
  report(await call<MailOutcome>(t, "POST", `/held/${encodeURIComponent(id)}/release`), opts.json);
}

/** `oxyc mail discard`: delete one held message for good. */
export async function runMailDiscard(
  ctx: Context,
  app: string,
  id: string,
  opts: { appEnv?: string; yes?: boolean; json: boolean }
): Promise<void> {
  if (!opts.yes) {
    throw usageError(
      "mail discard deletes the held message for good: pass --yes",
      "oxyc mail held lists what is held; oxyc mail release delivers it instead"
    );
  }
  const t = await target(ctx, "discard", app, opts.appEnv);
  const body = await call<Record<string, unknown>>(t, "DELETE", `/held/${encodeURIComponent(id)}`);
  const answer = body && Object.keys(body).length > 0 ? body : { id, discarded: true };
  write(opts.json ? JSON.stringify(answer) : `discarded ${id}`);
}
