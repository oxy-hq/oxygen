// `runPipelineSource`: drive a pipeline source function page by page, as the
// host's page task does, for a unit test.
//
// Each call sends `{ resource, cursor, limits }` (the host's `request_body`),
// reads the answer the way the host reads it, and carries the cursor into the
// next call while `hasMore` is true. An answer the host would refuse stops the
// run with the host's code: `source_failed` (a throw or a non-2xx, which the
// host retries), `source_page_invalid` (2xx, not a page), `record_not_object`,
// `page_too_large`, `cursor_too_large` (none retried).
//
// ```ts
// const t = createTestContext(manifest, { function: "pull-acme" });
// const run = await runPipelineSource(handler, t, { resource: "issues" });
// expect(run.failure).toBeUndefined();
// expect(run.pages.map((p) => p.cursor)).toEqual([{ at: 2 }, { at: 4 }]);
// ```
//
// Not part of the host contract: nothing here is held by the drift test.

import type {
  OxyFunctionContext,
  OxyFunctionHandler,
  OxyFunctionRequest
} from "../custom-app/function-context";
import {
  checkPipelinePage,
  DEFAULT_PIPELINE_PAGE_LIMITS,
  type PipelinePageLimits,
  type PipelineRecord
} from "../custom-app/pipeline-source";

export interface RunPipelineSourceOptions {
  resource: string;
  /** The cursor the first page starts from (default `null`: a first run). */
  cursor?: unknown;
  /**
   * The limits the host sends and checks (default: the host's defaults). Pass
   * `null` to send none, as a host from before `limits` was sent did; the page
   * is still checked against the defaults.
   */
  limits?: Partial<PipelinePageLimits> | null;
  /**
   * The limits the host checks each page against, when they differ from what
   * it sends: a host that sends no `limits` still enforces the pipeline's own
   * (default: what is sent, else the defaults).
   */
  hostLimits?: Partial<PipelinePageLimits>;
  /** Stop after this many pages even if the source says `hasMore` (default 100). */
  maxPages?: number;
}

/** One page the source answered, as the host read it. */
export interface PulledPage {
  /** The cursor this page was asked for. */
  from: unknown;
  /** What the host sent: `{ resource, cursor, limits? }`. */
  request: Record<string, unknown>;
  records: PipelineRecord[];
  cursor: unknown;
  hasMore: boolean;
}

/** Why the host would have stopped the run. */
export interface PullRefusal {
  code:
    | "source_failed"
    | "source_page_invalid"
    | "record_not_object"
    | "page_too_large"
    | "cursor_too_large";
  /** `source_failed` only: the host retries it. */
  retryable: boolean;
  message: string;
  /** The answer's status (none when the handler threw). */
  status?: number;
  /** The answer's body, parsed when it is JSON (a refusal's `error` is in it). */
  body?: unknown;
}

export interface PipelineSourceRun {
  /** Every page that passed, in order. */
  pages: PulledPage[];
  /** Every record of every page, in order. */
  records: PipelineRecord[];
  /** The cursor the host would store: the last passed page's, else the starting one. */
  cursor: unknown;
  /** `true` when the last page said `hasMore: false`. */
  done: boolean;
  /** Set when a page was refused; the run stops there. */
  failure?: PullRefusal;
}

/** What `runPipelineSource` calls the handler with: a context, or a test context holding one. */
export type PipelineSourceContext = OxyFunctionContext | { ctx: OxyFunctionContext };

function isTestContext(c: PipelineSourceContext): c is { ctx: OxyFunctionContext } {
  const inner = (c as { ctx?: unknown }).ctx;
  return typeof inner === "object" && inner !== null;
}

type Answer =
  | { page: { records: PipelineRecord[]; cursor: unknown; hasMore: boolean } }
  | { failure: PullRefusal };

function threw(e: unknown): Answer {
  return {
    failure: {
      code: "source_failed",
      retryable: true,
      message: e instanceof Error ? e.message : String(e)
    }
  };
}

function parsed(text: string): unknown {
  try {
    return JSON.parse(text);
  } catch {
    return undefined;
  }
}

function isPage(body: unknown): body is { records: unknown[]; cursor?: unknown; hasMore: boolean } {
  const page = body as { records?: unknown; hasMore?: unknown } | null | undefined;
  return (
    typeof page === "object" &&
    page !== null &&
    Array.isArray(page.records) &&
    typeof page.hasMore === "boolean"
  );
}

/** Read one answer the way `pull_page` and `check_page` do. */
async function readAnswer(
  resource: string,
  response: Response,
  limits: PipelinePageLimits
): Promise<Answer> {
  const text = await response.text();
  const body = parsed(text);
  const fail = (code: PullRefusal["code"], message: string): Answer => ({
    failure: {
      code,
      retryable: code === "source_failed",
      message,
      status: response.status,
      body: body ?? text
    }
  });
  if (response.status < 200 || response.status >= 300) {
    return fail("source_failed", `the source answered ${response.status}`);
  }
  if (!isPage(body)) {
    const records = (body as { records?: unknown } | null | undefined)?.records;
    const quoted = typeof records === "string" ? `: ${records}` : "";
    return fail(
      "source_page_invalid",
      `the source must return { records: [...], cursor, hasMore }; its answer is not a page${quoted}`
    );
  }
  const refused = checkPipelinePage(resource, body, limits);
  if (refused) return fail(refused.code as PullRefusal["code"], refused.message);
  return {
    page: {
      records: body.records as PipelineRecord[],
      cursor: body.cursor ?? null,
      hasMore: body.hasMore
    }
  };
}

/**
 * Pull pages from `handler` for `options.resource` until it says `hasMore:
 * false`, a page is refused, or `maxPages` is reached.
 *
 * The handler is called directly, not inside `t.run`: Node's `Response.json`
 * needs the `Buffer` that `t.run` removes, where the isolate's own `Response`
 * does not. `definePipelineSource` itself is held to the isolate's globals by
 * `src/pipelines/index.test.ts`.
 */
export async function runPipelineSource(
  handler: OxyFunctionHandler,
  context: PipelineSourceContext,
  options: RunPipelineSourceOptions
): Promise<PipelineSourceRun> {
  const { resource } = options;
  const sent =
    options.limits === null ? undefined : { ...DEFAULT_PIPELINE_PAGE_LIMITS, ...options.limits };
  const limits: PipelinePageLimits = {
    ...(sent ?? DEFAULT_PIPELINE_PAGE_LIMITS),
    ...options.hostLimits
  };
  const maxPages = options.maxPages ?? 100;
  const ctx = isTestContext(context) ? context.ctx : context;

  const pages: PulledPage[] = [];
  const result = (failure?: PullRefusal): PipelineSourceRun => ({
    pages,
    records: pages.flatMap((p) => p.records),
    cursor,
    done,
    ...(failure ? { failure } : {})
  });
  let cursor: unknown = options.cursor ?? null;
  let done = false;
  while (!done && pages.length < maxPages) {
    const request: Record<string, unknown> = { resource, cursor };
    if (sent) request.limits = sent;
    const req: OxyFunctionRequest = { method: "POST", headers: {}, body: JSON.stringify(request) };
    const answer = await Promise.resolve()
      .then(() => handler(req, ctx))
      .then((response) => readAnswer(resource, response, limits), threw);
    if ("failure" in answer) return result(answer.failure);
    pages.push({ from: cursor, request, ...answer.page });
    cursor = answer.page.cursor;
    done = !answer.page.hasMore;
  }
  return result();
}
