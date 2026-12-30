// One upstream GET through `ctx.fetch`, and what its answer means for the host:
// a value, a retry (a plain throw: the host's `source_failed`, retried with
// backoff) or a stop (`PipelineSourceError`: answered so the host does not retry).
//
// The status rule is airway's `is_transient_status`: 408, 429, 500, 502, 503 and
// 504 are worth a retry; any other non-2xx is a refusal a retry cannot fix (a bad
// token, a missing repo, a malformed request). The isolate has no timers, so a
// 429 is not waited out here: the host's own backoff does that. `ctx.fetch`
// returns no response headers, so `Retry-After` cannot be read.

import type { OxyFunctionContext } from "../custom-app/function-context";
import { PipelineSourceError } from "../custom-app/pipeline-source";
import type { RestAuth, RestSourceConfig } from "./types";
import { clip, withParam } from "./values";

/**
 * Thrown for an answer worth retrying (a 429, a 503, a rate-limit body). Any
 * plain throw is retried by the host; this one names the status for the run
 * record and for a test.
 */
export class RetryableSourceError extends Error {
  override readonly name = "RetryableSourceError" as const;
  readonly status: number | undefined;

  constructor(message: string, status?: number) {
    super(message);
    this.status = status;
    Object.setPrototypeOf(this, RetryableSourceError.prototype);
  }
}

/** airway's `is_transient_status`: the statuses a retry can change. */
export const TRANSIENT_STATUSES: readonly number[] = [408, 429, 500, 502, 503, 504];

/** `GET /path` for a message: the URL without its origin and query, which may hold a key. */
export function describeRequest(url: string): string {
  const path = url.replace(/^https?:\/\/[^/?#]+/i, "").split(/[?#]/, 1)[0];
  return `GET ${path || "/"}`;
}

function credential(ctx: OxyFunctionContext, auth: RestAuth): string {
  const value = ctx.env?.[auth.env];
  if (typeof value !== "string" || value === "") {
    throw new PipelineSourceError(
      `ctx.env.${auth.env} is not set: add it as an app secret, or share a workspace secret of that name with the app`,
      "source_config"
    );
  }
  return value;
}

/** The URL and headers for one request, with the credential applied. */
export function signed(
  ctx: OxyFunctionContext,
  config: RestSourceConfig,
  url: string
): { url: string; headers: Record<string, string> } {
  const headers: Record<string, string> = { Accept: "application/json", ...config.headers };
  const auth = config.auth;
  if (auth === undefined) return { url, headers };
  const value = credential(ctx, auth);
  if ("query" in auth) return { url: withParam(url, auth.query, value), headers };
  const header = auth.header ?? "Authorization";
  const prefix = auth.prefix ?? (header.toLowerCase() === "authorization" ? "Bearer " : "");
  headers[header] = `${prefix}${value}`;
  return { url, headers };
}

function parse(text: string): unknown {
  try {
    return JSON.parse(text);
  } catch {
    return text;
  }
}

/** The answer's status and body as the default rule reads them (module docs). */
function judge(status: number, body: unknown, request: string): void {
  if (status >= 200 && status < 300) {
    if (typeof body === "string") {
      throw new RetryableSourceError(`${request} answered ${status} with a body that is not JSON`);
    }
    return;
  }
  const detail = clip(typeof body === "string" ? body : (JSON.stringify(body) ?? ""), 60);
  const message = `${request} answered ${status}${detail ? `: ${detail}` : ""}`;
  if (TRANSIENT_STATUSES.includes(status)) throw new RetryableSourceError(message, status);
  const code = status === 401 || status === 403 ? "source_unauthorized" : "source_http_error";
  throw new PipelineSourceError(message, code);
}

/** GET `url` and return its parsed JSON body, or throw as the module docs say. */
export async function getJson(
  ctx: OxyFunctionContext,
  config: RestSourceConfig,
  resource: string,
  url: string
): Promise<unknown> {
  const request = signed(ctx, config, url);
  const answer = await ctx.fetch(request.url, { method: "GET", headers: request.headers });
  const body = parse(answer.body);
  config.check?.({ status: answer.status, body, resource });
  judge(answer.status, body, describeRequest(url));
  return body;
}
