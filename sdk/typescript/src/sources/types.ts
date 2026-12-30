// The configuration `restSource` takes, and the cursor it keeps. Types only.

import type { OxyFunctionContext } from "../custom-app/function-context";
import type {
  PipelinePage,
  PipelinePageInput,
  PipelineRecord
} from "../custom-app/pipeline-source";

/**
 * Where the credential goes. The value is read from `ctx.env[env]` on every
 * page (an app secret, or a workspace secret shared with the app), never from
 * the cursor, so it is never stored.
 */
export type RestAuth =
  | {
      /** The `ctx.env` key holding the token. */
      env: string;
      /** The header to send it in (default `Authorization`). */
      header?: string;
      /** Written before the value (default `"Bearer "` for `Authorization`, else none). */
      prefix?: string;
    }
  | {
      env: string;
      /** Send it as this query parameter instead of a header (e.g. `api_key`). */
      query: string;
    };

/**
 * How the API pages. Every strategy reads its position from the response body,
 * except `page` with `link: true`, which reads the `Link` response header.
 */
export type RestPagination =
  | { type: "none" }
  | {
      /** `?page=1&per_page=100`, `?page=2…`, done on a short page. */
      type: "page";
      /** The page parameter (default `page`). */
      param?: string;
      /** The page-size parameter (default `per_page`). */
      sizeParam?: string;
      /** Records asked for per request (default 100; never more than `limits.recordsPerPage`). */
      size?: number;
      /** The first page's number (default 1). */
      start?: number;
      /**
       * Read the next page number from the `Link` header's `rel="next"` URL
       * (GitHub), and stop when there is none, instead of on a short page. A
       * response without a `Link` header (a server older than January 2027
       * sends no headers), or a next URL with no later `param`, falls back to
       * the short-page rule. A next URL on another origin than `baseUrl` stops
       * the run. The cursor keeps only the number.
       */
      link?: boolean;
    }
  | {
      /** `?offset=0&limit=100`, `?offset=100…`, done on a short page. */
      type: "offset";
      param?: string;
      sizeParam?: string;
      size?: number;
    }
  | {
      /** A token in the body (`response_metadata.next_cursor`) sent back as `param`. Done when it is empty. */
      type: "token";
      /** Dot path to the token in the body. */
      path: string;
      /** The parameter to send it in (default `cursor`). */
      param?: string;
      sizeParam?: string;
      size?: number;
    }
  | {
      /**
       * A next-page URL in the body (`paging.next`), fetched as is. Done when
       * it is empty. A URL on another origin than `baseUrl` is refused: the
       * credential would go with it.
       */
      type: "next_url";
      path: string;
      sizeParam?: string;
      size?: number;
    };

/**
 * Pull only what changed since the last run, by a record field the API can
 * filter or sort on. Delivery is at least once: records at the boundary come
 * again on the next run, so keep a primary key downstream.
 */
export interface RestIncremental {
  /** Dot path to the field in each record (`updated_at`, `commit.committer.date`, `ts`). */
  field: string;
  /**
   * The query parameter the API filters by (`since`, `oldest`). Sent with the
   * watermark on every request of the run. Required for `order: "asc"`.
   */
  param?: string;
  /**
   * The order the API returns records in. `asc` (oldest first, filtered by
   * `param`): with page paging the watermark moves forward every page, so a
   * record updated mid-run cannot shift another out of view. `desc` (newest
   * first): pages are read from the newest until a record older than the
   * watermark, then the newest value seen becomes the next watermark.
   */
  order: "asc" | "desc";
  /** The watermark of the very first run (default: none, so everything). */
  initial?: string;
  /**
   * The value to send as `param` for a record value `v` (default `v`). GitHub
   * sends a second earlier, so a filter that is exclusive still returns the
   * records that share the last timestamp.
   */
  toParam?: (value: string) => string;
  /**
   * With `partitions`: the watermark for the next run from the clock at the
   * start of this one (epoch ms, already less `overlapMs`), in the API's
   * format. Required with partitions, where the newest value of one partition
   * says nothing about another.
   */
  fromClock?: (ms: number) => string;
  /** With `fromClock`: how far back of the run's start the next one begins (default 60 s). */
  overlapMs?: number;
}

/** One resource of a {@link restSource}. */
export interface RestResource {
  /**
   * Path under `baseUrl` (`/repos/acme/web/issues`). With `partitions`,
   * `{partition}` is replaced by each value, URL-encoded.
   */
  path: string;
  /** Query parameters sent on every request. `{partition}` is replaced in values too. */
  params?: Record<string, string>;
  /** Dot path to the record array in the body (`data`, `channels`); default the body itself. */
  records?: string;
  /** Default `{ type: "none" }`. */
  paginate?: RestPagination;
  incremental?: RestIncremental;
  /**
   * Read the resource once per value (one per Slack channel). Each record gets
   * the value in `key`. The cursor keeps an index and how many values the
   * watermark covers, so the list may only grow at the end: a value appended
   * later is read from `incremental.initial`, its whole history, while a value
   * inserted or removed elsewhere shifts the others.
   */
  partitions?: { values: readonly string[]; key: string };
  /** Reshape or drop (`null`) each record. Runs after the incremental filter. */
  map?: (record: PipelineRecord, meta: { partition?: string }) => PipelineRecord | null;
}

/** What a response's status and body mean, for an API with its own error rule. */
export interface RestErrorContext {
  status: number;
  /** The parsed body, or the raw text when it is not JSON. */
  body: unknown;
  resource: string;
}

export interface RestSourceConfig {
  /** `https://api.github.com` — no trailing slash needed. */
  baseUrl: string;
  auth?: RestAuth;
  /** Headers sent on every request. */
  headers?: Record<string, string>;
  resources: Record<string, RestResource>;
  /**
   * Inspect every answer before the default rule. Throw a plain `Error` for a
   * retry, a `PipelineSourceError` to stop, or return nothing to fall through.
   * Slack answers 200 with `{ ok: false, error }`; GitHub answers a rate limit
   * with 403.
   */
  check?: (answer: RestErrorContext) => void;
  /**
   * Upstream requests one page may make (default 4). The page stops early when
   * the next request could push it past `recordsPerPage`, when another
   * response twice the largest so far would not fit `pageBytes`, or near the
   * deadline. One response is never split: it must fit `pageBytes` alone, so
   * lower the pagination `size` for very large records.
   */
  requestsPerPage?: number;
}

/**
 * The cursor `restSource` stores between pages: a position, never data. Every
 * field is small (a page number, a token, a timestamp), so it stays well under
 * `limits.cursorBytes`.
 */
export interface RestCursor {
  /** The watermark this run filters by. */
  since?: string;
  /** The newest incremental value seen this run (desc order). */
  top?: string;
  /** The page number or offset. */
  page?: number;
  /** The body token or next URL. */
  token?: string;
  /** Which partition is being read. */
  part?: number;
  /** When this run began, epoch ms (with partitions). */
  started?: number;
  /**
   * How many partitions `since` covers (with partitions). One appended to the
   * list since then starts from `incremental.initial`.
   */
  covered?: number;
}

/** What `restSource` returns: spread into `definePipelineSource`. */
export interface RestSourceHandlers {
  resources: Record<
    string,
    (ctx: OxyFunctionContext, page: PipelinePageInput<RestCursor>) => Promise<PipelinePage>
  >;
}
