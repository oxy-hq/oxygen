// A pipeline source: the Oxy Function a pipeline pulls its pages from
// (`"pipelineSource": true` in `oxy-app.json`, run under the `pipeline` trigger).
//
// The host calls it once per page with `{ resource, cursor, limits }` and expects
// `{ records, cursor, hasMore }` back. `definePipelineSource` reads the request,
// hands the declared resource's handler its cursor, the page limits and a
// deadline, and checks the page against the limits before answering, so a page
// the host would refuse is refused here, naming the limit.
//
// Import it from `@oxy-hq/sdk/pipelines`, never a runtime value from the
// `@oxy-hq/sdk` root: the root pulls in React, which throws `process is not
// defined` in the function isolate.
//
// ```ts
// import { definePipelineSource } from "@oxy-hq/sdk/pipelines";
//
// export default definePipelineSource({
//   timeoutSeconds: 300, // the function's timeoutSeconds in oxy-app.json
//   resources: {
//     async issues(ctx, { cursor, limits }) {
//       const since = (cursor as { since?: string } | null)?.since ?? "";
//       const res = await ctx.fetch(`https://api.example.com/issues?since=${since}&limit=${Math.min(100, limits.recordsPerPage)}`);
//       const records = JSON.parse(res.body) as { id: string; updated_at: string }[];
//       return { records, cursor: { since: records.at(-1)?.updated_at ?? since }, hasMore: records.length === 100 };
//     },
//   },
// });
// ```
//
// WHAT THE HOST RETRIES. A thrown error, or an answer outside 2xx, is
// `source_failed` and retried (five times, backing off to two minutes), which is
// right for a flaky upstream. A refusal that a retry cannot fix (an undeclared
// resource, a record that is not an object, a page over a limit, a request that
// is not a page request) must not be retried, and the only answer the host does
// not retry is a 2xx body that is not a page (`source_page_invalid`). The host
// keeps its parse error, not the body, so the refusal puts its message where the
// parse error quotes it: `{ "records": "<message>", "hasMore": false, "error": … }`.
// The run record then reads `… invalid type: string "<message>", expected a
// sequence …`. Throw {@link PipelineSourceError} from a handler for the same
// treatment; any other throw is retried.
//
// Pure TypeScript, no React, and nothing the isolate lacks: no `TextEncoder`
// (bytes are counted by hand), no timers (the deadline is a timestamp).

import type { OxyFunctionContext, OxyFunctionHandler } from "./function-context";

/**
 * The limits the host enforces on one page: the pipeline's `limits` in
 * `oxy-app.json` over the defaults. A page over any of them is refused and not
 * retried.
 */
export interface PipelinePageLimits {
  /** Records in one page (default 5,000; ceiling 25,000). */
  recordsPerPage: number;
  /** The page's `records` array serialized as JSON, in bytes (default 8 MiB; ceiling 16 MiB). */
  pageBytes: number;
  /** The page's `cursor` serialized as JSON, in bytes (default 4 KiB; ceiling 16 KiB). */
  cursorBytes: number;
}

/** The host's default page limits, used for any limit a request does not carry. */
export const DEFAULT_PIPELINE_PAGE_LIMITS: Readonly<PipelinePageLimits> = Object.freeze({
  recordsPerPage: 5000,
  pageBytes: 8 * 1024 * 1024,
  cursorBytes: 4096
});

/**
 * What the host sends a source for one page. `limits` is absent from a host
 * older than the change that sends it; {@link definePipelineSource} fills the
 * defaults in.
 */
export interface PipelinePageRequest {
  resource: string;
  /** What this source returned as `cursor` last time for this resource, or `null`. */
  cursor: unknown;
  limits?: Partial<PipelinePageLimits>;
}

/** One record: a JSON object. Each becomes a row (nested objects and arrays become child tables). */
export type PipelineRecord = Record<string, unknown>;

/** What a resource handler returns for one page. */
export interface PipelinePage {
  records: PipelineRecord[];
  /**
   * Where the next page starts, handed back as `cursor` on the next call. Any
   * JSON; `undefined` is sent as `null`. A position, never data: it has to fit
   * `limits.cursorBytes`.
   */
  cursor?: unknown;
  /** `true` to be called again at once with `cursor`; `false` when caught up. */
  hasMore: boolean;
}

/** What a resource handler is given besides `ctx`. */
export interface PipelinePageInput<C = unknown> {
  resource: string;
  /** What this source returned as `cursor` last time for this resource, or `null` on the first page. */
  cursor: C | null;
  /**
   * The limits to size this page by: the request's, with the default
   * (`DEFAULT_PIPELINE_PAGE_LIMITS`) for any field the host left out. The
   * returned page is checked against the request's limits, with the ceiling
   * (`CEILING_PIPELINE_PAGE_LIMITS`) for a missing field, so the host's own
   * check has the last word.
   */
  limits: PipelinePageLimits;
  /**
   * When to stop fetching and return what you have, as epoch milliseconds: the
   * run's timeout less a margin. A timestamp, not an `AbortSignal`: the isolate
   * has no timers, so a signal could never fire, and `ctx.fetch` takes none.
   */
  deadline: number;
  /** Milliseconds until `deadline` (negative once past it). */
  timeLeft(): number;
}

/** One resource's page puller. */
export type PipelineResourceHandler<C = unknown> = (
  ctx: OxyFunctionContext,
  page: PipelinePageInput<C>
) => Promise<PipelinePage> | PipelinePage;

export interface PipelineSourceDefinition {
  /**
   * One handler per resource the pipeline declares, by name. A request for a
   * resource not here is refused (not retried).
   */
  // biome-ignore lint/suspicious/noExplicitAny: a handler names its own cursor type
  resources: Record<string, PipelineResourceHandler<any>>;
  /**
   * The function's `timeoutSeconds` in `oxy-app.json`, which the deadline is
   * counted from. Defaults to 10, the host's default when the manifest sets
   * none; the host caps it at 300.
   */
  timeoutSeconds?: number;
  /**
   * How long before the timeout the deadline falls, in milliseconds. Defaults
   * to a tenth of the timeout, at least 1 s and at most 30 s (270 s of a 300 s
   * run), which leaves room to serialize and answer.
   */
  marginMs?: number;
}

/**
 * Throw from a resource handler to refuse the page without a retry: a retry
 * cannot help (a bad credential the source cannot fix alone, a cursor it no
 * longer understands). The message reaches the pipeline's run record. Any other
 * thrown error is retried.
 */
export class PipelineSourceError extends Error {
  override readonly name = "PipelineSourceError" as const;
  readonly code: string;

  constructor(message: string, code = "source_refused") {
    super(message);
    this.code = code;
    Object.setPrototypeOf(this, PipelineSourceError.prototype);
  }
}

/** The host's timeout ceiling for any function run, in seconds. */
const MAX_TIMEOUT_SECONDS = 300;
/** The host's timeout when a function's manifest entry sets none, in seconds. */
const DEFAULT_TIMEOUT_SECONDS = 10;
/**
 * The run record keeps 300 characters of the error, and the host's text comes
 * first: `the source must return { records: [...], cursor, hasMore }; its answer
 * does not parse: invalid type: string "` (109 characters). What is left, less
 * a little for quotes serde escapes, is the message's room.
 */
const MAX_MESSAGE_CHARS = 185;

/**
 * Bytes `text` takes in UTF-8, counted without `TextEncoder` (absent in
 * the isolate). A lone surrogate is counted as the 3-byte U+FFFD the host sees.
 */
export function utf8Length(text: string): number {
  let bytes = 0;
  for (let i = 0; i < text.length; i++) {
    const c = text.charCodeAt(i);
    if (c < 0x80) bytes += 1;
    else if (c < 0x800) bytes += 2;
    else if (c >= 0xd800 && c <= 0xdbff && i + 1 < text.length) {
      const next = text.charCodeAt(i + 1);
      if (next >= 0xdc00 && next <= 0xdfff) {
        bytes += 4;
        i++;
      } else bytes += 3;
    } else bytes += 3;
  }
  return bytes;
}

/** A positive whole number, or `undefined`. */
function positive(value: unknown): number | undefined {
  return typeof value === "number" && Number.isInteger(value) && value > 0 ? value : undefined;
}

/**
 * The highest limits a pipeline may set (`CEILING_LIMITS`): what a page is
 * checked against for any limit the request did not carry, since the pipeline
 * may have raised it and only the host knows.
 */
export const CEILING_PIPELINE_PAGE_LIMITS: Readonly<PipelinePageLimits> = Object.freeze({
  recordsPerPage: 25_000,
  pageBytes: 16 * 1024 * 1024,
  cursorBytes: 16 * 1024
});

function limitsFrom(limits: unknown, fallback: Readonly<PipelinePageLimits>): PipelinePageLimits {
  const given =
    typeof limits === "object" && limits !== null ? (limits as Record<string, unknown>) : {};
  return {
    recordsPerPage: positive(given.recordsPerPage) ?? fallback.recordsPerPage,
    pageBytes: positive(given.pageBytes) ?? fallback.pageBytes,
    cursorBytes: positive(given.cursorBytes) ?? fallback.cursorBytes
  };
}

/**
 * The limits a handler is told: the request's, with each missing or unusable
 * field at its default (advice for sizing the page).
 */
export function resolvePipelineLimits(limits: unknown): PipelinePageLimits {
  return limitsFrom(limits, DEFAULT_PIPELINE_PAGE_LIMITS);
}

/**
 * The limits a page is checked against: the request's, with each missing field
 * at the ceiling. A host that sends no `limits` may still enforce a raised one,
 * so the SDK refuses only what no pipeline could accept and leaves the rest to
 * the host.
 */
export function enforcedPipelineLimits(limits: unknown): PipelinePageLimits {
  return limitsFrom(limits, CEILING_PIPELINE_PAGE_LIMITS);
}

/** Why a page was refused before it reached the host. */
export interface PipelinePageRefusal {
  /** The host's name for it: `page_too_large`, `cursor_too_large`, `record_not_object`, … */
  code: string;
  message: string;
}

function invalid(resource: string, what: string): PipelinePageRefusal {
  return { code: "source_page_invalid", message: `resource \`${resource}\`: ${what}` };
}

/** The page's shape, or why it is not a page. */
function shapeOf(
  resource: string,
  page: unknown
): { records: unknown[]; cursor: unknown } | PipelinePageRefusal {
  if (typeof page !== "object" || page === null || Array.isArray(page)) {
    return invalid(resource, "the handler must return { records, cursor, hasMore }");
  }
  const { records, hasMore, cursor } = page as Partial<PipelinePage>;
  if (!Array.isArray(records)) {
    return invalid(resource, "the handler's records must be an array of objects");
  }
  if (typeof hasMore !== "boolean") {
    return invalid(resource, "the handler's hasMore must be true or false");
  }
  return { records, cursor };
}

function notObject(resource: string, i: number, why: string): PipelinePageRefusal {
  return { code: "record_not_object", message: `resource \`${resource}\`: record ${i} is ${why}` };
}

/** One record's JSON, or why it is not an object JSON can hold. */
function recordJson(resource: string, record: unknown, i: number): string | PipelinePageRefusal {
  if (typeof record !== "object" || record === null || Array.isArray(record)) {
    return notObject(resource, i, `${describe(record)}; every record must be a JSON object`);
  }
  let json: string | undefined;
  try {
    json = JSON.stringify(record);
  } catch (e) {
    return notObject(resource, i, `not JSON (${e instanceof Error ? e.message : String(e)})`);
  }
  if (json === undefined || !json.startsWith("{")) {
    return notObject(resource, i, `${describe(record)}; every record must be a JSON object`);
  }
  return json;
}

/** The records' serialized bytes as `PageSize::of` counts them, or the first bad record. */
function recordsBytes(resource: string, records: unknown[]): number | PipelinePageRefusal {
  // Each record's bytes, a comma between, and the brackets.
  let bytes = records.length > 0 ? records.length + 1 : 2;
  for (let i = 0; i < records.length; i++) {
    const json = recordJson(resource, records[i], i);
    if (typeof json !== "string") return json;
    bytes += utf8Length(json);
  }
  return bytes;
}

/**
 * Check a handler's page as the host will, in the host's order: the shape, the
 * record count, the records' bytes, the cursor's bytes. `null` when it passes.
 */
export function checkPipelinePage(
  resource: string,
  page: unknown,
  limits: PipelinePageLimits
): PipelinePageRefusal | null {
  const shape = shapeOf(resource, page);
  if ("code" in shape) return shape;
  const { records, cursor } = shape;
  if (records.length > limits.recordsPerPage) {
    return {
      code: "page_too_large",
      message: `resource \`${resource}\` returned ${records.length} records in one page; the limit is ${limits.recordsPerPage} (limits.recordsPerPage). Return fewer with hasMore: true`
    };
  }
  const pageBytes = recordsBytes(resource, records);
  if (typeof pageBytes !== "number") return pageBytes;
  if (pageBytes > limits.pageBytes) {
    return {
      code: "page_too_large",
      message: `resource \`${resource}\` returned a ${pageBytes} byte page; the limit is ${limits.pageBytes} bytes (limits.pageBytes). Return fewer records with hasMore: true`
    };
  }
  const cursorBytes = utf8Length(JSON.stringify(cursor ?? null) ?? "null");
  if (cursorBytes > limits.cursorBytes) {
    return {
      code: "cursor_too_large",
      message: `resource \`${resource}\` returned a ${cursorBytes} byte cursor; the limit is ${limits.cursorBytes} bytes (limits.cursorBytes). A cursor is a position, never data`
    };
  }
  return null;
}

function describe(value: unknown): string {
  if (value === null) return "null";
  if (Array.isArray(value)) return "an array";
  return `a ${typeof value}`;
}

/**
 * The answer for a refusal the host must not retry: 2xx, and not a page, with
 * the message in `records` so the host's parse error quotes it (module docs).
 */
export function pipelineRefusal(refusal: PipelinePageRefusal): Response {
  const text = `${refusal.code}: ${refusal.message}`;
  const message =
    text.length > MAX_MESSAGE_CHARS ? `${text.slice(0, MAX_MESSAGE_CHARS - 1)}…` : text;
  return Response.json({ records: message, hasMore: false, error: refusal });
}

function deadlineOf(definition: PipelineSourceDefinition, start: number): number {
  const seconds = Math.min(
    positive(definition.timeoutSeconds) ?? DEFAULT_TIMEOUT_SECONDS,
    MAX_TIMEOUT_SECONDS
  );
  const timeoutMs = seconds * 1000;
  const margin =
    typeof definition.marginMs === "number" && definition.marginMs >= 0
      ? Math.min(definition.marginMs, timeoutMs)
      : Math.min(30_000, Math.max(1000, timeoutMs / 10));
  return start + timeoutMs - margin;
}

/** The request as a page request, or why it is not one. */
function readRequest(body: string): PipelinePageRequest | PipelinePageRefusal {
  let request: unknown;
  try {
    request = JSON.parse(body);
  } catch {
    request = null;
  }
  const resource =
    typeof request === "object" && request !== null
      ? (request as { resource?: unknown }).resource
      : undefined;
  if (typeof resource === "string") return request as PipelinePageRequest;
  return {
    code: "source_request_invalid",
    message:
      "the request is not a pipeline page request { resource, cursor }; a pipeline source runs only under the pipeline trigger"
  };
}

function unknownResource(resource: string, declared: string[]): PipelinePageRefusal {
  const names = declared.length > 0 ? declared.map((r) => `\`${r}\``).join(", ") : "none";
  return {
    code: "resource_unknown",
    message: `resource \`${resource}\` has no handler in definePipelineSource; it declares ${names}`
  };
}

/** Run the handler; a `PipelineSourceError` becomes a refusal, any other throw propagates. */
async function pull(
  handler: PipelineResourceHandler,
  ctx: OxyFunctionContext,
  input: PipelinePageInput
): Promise<unknown> {
  try {
    return await handler(ctx, input);
  } catch (e) {
    if (!(e instanceof PipelineSourceError)) throw e;
    return pipelineRefusal({
      code: e.code,
      message: `resource \`${input.resource}\`: ${e.message}`
    });
  }
}

/**
 * Wrap per-resource page pullers as a pipeline source function's default
 * export (module docs). Each call reads `{ resource, cursor, limits }`, runs
 * that resource's handler, checks its page against the limits and answers
 * `{ records, cursor, hasMore }`.
 */
export function definePipelineSource(definition: PipelineSourceDefinition): OxyFunctionHandler {
  const resources = definition.resources;
  const declared = Object.keys(resources);
  return async (req, ctx) => {
    const start = Date.now();
    const request = readRequest(req.body);
    if ("code" in request) return pipelineRefusal(request);
    const { resource, cursor, limits: given } = request;
    if (!declared.includes(resource) || typeof resources[resource] !== "function") {
      return pipelineRefusal(unknownResource(resource, declared));
    }
    const deadline = deadlineOf(definition, start);
    const page = await pull(resources[resource], ctx, {
      resource,
      cursor: cursor ?? null,
      limits: resolvePipelineLimits(given),
      deadline,
      timeLeft: () => deadline - Date.now()
    });
    if (page instanceof Response) return page;
    const refused = checkPipelinePage(resource, page, enforcedPipelineLimits(given));
    if (refused) return pipelineRefusal(refused);
    const { records, cursor: next, hasMore } = page as PipelinePage;
    return Response.json({ records, cursor: next ?? null, hasMore });
  };
}
