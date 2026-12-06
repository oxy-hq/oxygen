// The Oxy Function read plane on the wire: what a query-mode call sends, what
// the server answers, and the invalidation stream. A read-only function that
// declares `reactive` can have its result reused until data it read changes;
// these are the names both sides use for it.
//
// The server speaks the same names, and a test on its side reads this file and
// fails when a string here differs from its own: change both together.

/** Request header asking for a query-mode call. */
export const FN_MODE_HEADER = "x-oxy-fn-mode";
/** The one value {@link FN_MODE_HEADER} takes. */
export const FN_MODE_QUERY = "query";
/** Query parameter that skips the lookup and runs; the result is still stored. */
export const FN_REFRESH_PARAM = "refresh";
/** The `error` of the 409 a query-mode call to a function without `readOnly: true` answers. */
export const FN_NOT_READ_ONLY_ERROR = "FunctionNotReadOnly";

/** Response header saying what the lookup did ({@link FnCacheHeader}). */
export const FN_CACHE_HEADER = "x-oxy-fn-cache";
/** Response header: the result's dependency tags, comma-separated, or {@link FN_ALL_DEPS}. */
export const FN_DEPS_HEADER = "x-oxy-fn-deps";
/** Response header on a call that wrote: the tags it invalidated, or {@link FN_ALL_DEPS}. */
export const FN_INVALIDATED_HEADER = "x-oxy-fn-invalidated";
/** Response header: the seconds the result may be reused for. */
export const FN_MAX_AGE_HEADER = "x-oxy-fn-max-age";
/** Every dependency: anything in the project may have changed it. */
export const FN_ALL_DEPS = "*";
/** The most tags a deps or invalidated header lists before it says {@link FN_ALL_DEPS}. */
export const FN_MAX_DEP_TAGS = 32;
/** `cache-control` of a query-mode answer: the browser's HTTP cache never keeps it. */
export const FN_CACHE_CONTROL = "private, no-store";
/** Characters of an `etag` between its quotes. */
export const FN_ETAG_CHARS = 22;

/** The invalidation stream, under the app's root: `GET <app>/__oxy/fn-events`. */
export const FN_EVENTS_PATH = "__oxy/fn-events";
/** First event on the stream: from here on, every invalidation is told. */
export const FN_EVENT_OPEN = "open";
/** Some results are stale; data is {@link FnInvalidateEvent}. */
export const FN_EVENT_INVALIDATE = "invalidate";
/** The server may have missed invalidations: every result is stale. */
export const FN_EVENT_RESET = "reset";

/** Why a result was not stored: the `reason` of `uncacheable;reason=<code>`. */
export const FN_UNCACHEABLE_REASONS = [
  "sql_unsure",
  "non_table_relation",
  "user_function",
  "system_catalog",
  "random",
  "external_fetch",
  "storage",
  "unclassified_op",
  "too_many_deps",
  "too_large",
  "non_success",
  "no_catalog"
] as const;
export type FnUncacheableReason = (typeof FN_UNCACHEABLE_REASONS)[number];

/** What a lookup did: the `x-oxy-fn-cache` value, without a reason. */
export const FN_CACHE_STATUSES = [
  "hit",
  "miss",
  "revalidated",
  "bypass",
  "observe-match",
  "observe-mismatch",
  "uncacheable",
  "off"
] as const;
export type FnCacheStatus = (typeof FN_CACHE_STATUSES)[number];

/**
 * An `x-oxy-fn-cache` value: a {@link FnCacheStatus}, and for `uncacheable`
 * its reason, as `uncacheable;reason=too_large`.
 */
export type FnCacheHeader =
  | Exclude<FnCacheStatus, "uncacheable">
  | `uncacheable;reason=${FnUncacheableReason}`;

/** The data of an {@link FN_EVENT_INVALIDATE} event. */
export interface FnInvalidateEvent {
  /** The tags whose results are stale. */
  tags: string[];
  /** Every result of the app is stale. */
  all: boolean;
}
