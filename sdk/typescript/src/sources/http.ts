// One upstream GET through `ctx.fetch`, and what its answer means for the host:
// a value, a retry (a plain throw: the host's `source_failed`, retried with
// backoff) or a stop (`PipelineSourceError`: answered so the host does not retry).
//
// The status rule is airway's `is_transient_status`: 408, 429, 500, 502, 503 and
// 504 are worth a retry; any other non-2xx is a refusal a retry cannot fix (a bad
// token, a missing repo, a malformed request).
//
// A 429 or 503 with a `Retry-After` the page has time for is waited out and sent
// once more, inside the page. The wait is `ctx.sleep`, the function isolate's
// timer; where the context has none (a server older than January 2027, or a
// hand-built ctx) it is `setTimeout` (Node: tests, `oxyc fn dev`); with neither,
// or when `ctx.sleep` refuses the wait, the answer throws `RetryableSourceError`
// at once and the host's own backoff waits instead. A server older than January
// 2027 sends no headers either, which reads the same as no `Retry-After`.

import type { OxyFetchResult, OxyFunctionContext } from "../custom-app/function-context";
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
function judge(answer: OxyFetchResult, body: unknown, request: string): void {
  const status = answer.status;
  if (status >= 200 && status < 300) {
    if (typeof body === "string") {
      throw new RetryableSourceError(`${request} answered ${status} with a body that is not JSON`);
    }
    return;
  }
  const detail = clip(typeof body === "string" ? body : (JSON.stringify(body) ?? ""), 60);
  const message = `${request} answered ${status}${detail ? `: ${detail}` : ""}`;
  if (TRANSIENT_STATUSES.includes(status)) {
    const after = answer.headers?.["retry-after"];
    throw new RetryableSourceError(
      after ? `${message} (Retry-After: ${clip(after, 40)})` : message,
      status
    );
  }
  const code = status === 401 || status === 403 ? "source_unauthorized" : "source_http_error";
  throw new PipelineSourceError(message, code);
}

/**
 * Milliseconds a `Retry-After` value asks for: delta-seconds (`"30"`) or an
 * HTTP-date, counted from `now` (a date in the past is `0`). `undefined` when
 * absent or unreadable.
 */
export function retryAfterMs(value: string | undefined, now: number): number | undefined {
  const v = value?.trim();
  if (!v) return undefined;
  if (/^\d+$/.test(v)) return Number(v) * 1000;
  const at = Date.parse(v);
  return Number.isFinite(at) ? Math.max(0, at - now) : undefined;
}

type Sleep = (ms: number) => Promise<void>;

/**
 * A wait of `ms`: `ctx.sleep` when the context has it, else `setTimeout`, else
 * `undefined` (no timer at all).
 */
function sleeper(ctx: OxyFunctionContext): Sleep | undefined {
  const own = ctx.sleep;
  if (typeof own === "function") return (ms) => own.call(ctx, ms);
  const timer = (globalThis as { setTimeout?: (fn: () => void, ms: number) => unknown }).setTimeout;
  if (typeof timer !== "function") return undefined;
  return (ms) => new Promise<void>((resolve) => void timer(resolve, ms));
}

/**
 * Wait `ms` with `sleep`; `false` when it refused (`ctx.sleep` throws for a
 * wait past the run's deadline rather than cut it short), so the caller
 * throws a retryable error instead of a plain one.
 */
async function waited(sleep: Sleep, ms: number): Promise<boolean> {
  try {
    await sleep(ms);
    return true;
  } catch {
    return false;
  }
}

/**
 * How long to wait before the one retry: the answer is a 429 or 503 with a
 * readable `Retry-After`, and the wait plus a request as slow as this one
 * (twice over) and a second still fit `timeLeft`. Otherwise `undefined`.
 */
export function retryWait(
  answer: OxyFetchResult,
  tookMs: number,
  timeLeft: (() => number) | undefined
): number | undefined {
  if ((answer.status !== 429 && answer.status !== 503) || timeLeft === undefined) return undefined;
  const ms = retryAfterMs(answer.headers?.["retry-after"], Date.now());
  if (ms === undefined) return undefined;
  return ms + tookMs * 2 + 1000 <= timeLeft() ? ms : undefined;
}

/** One answer: its parsed body and its response headers (`{}` from an older server). */
export interface JsonAnswer {
  body: unknown;
  headers: Record<string, string>;
}

/**
 * GET `url` and return its parsed JSON body and headers, or throw as the
 * module docs say. `timeLeft` is the page's; without it no `Retry-After` is
 * waited out.
 */
export async function getJson(
  ctx: OxyFunctionContext,
  config: RestSourceConfig,
  resource: string,
  url: string,
  timeLeft?: () => number
): Promise<JsonAnswer> {
  const request = signed(ctx, config, url);
  const send = () => ctx.fetch(request.url, { method: "GET", headers: request.headers });
  const began = Date.now();
  let answer = await send();
  const wait = retryWait(answer, Date.now() - began, timeLeft);
  const sleep = wait === undefined ? undefined : sleeper(ctx);
  if (wait !== undefined && sleep !== undefined && (await waited(sleep, wait))) {
    answer = await send();
  }
  const body = parse(answer.body);
  config.check?.({ status: answer.status, body, resource });
  judge(answer, body, describeRequest(url));
  return { body, headers: answer.headers ?? {} };
}
