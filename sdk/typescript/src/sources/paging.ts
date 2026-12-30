// One upstream response read as records and the next position: the pagination
// strategies and the incremental watermark. Pure functions of (plan, cursor,
// body and headers); `rest.ts` makes the requests.

import { type PipelineRecord, PipelineSourceError } from "../custom-app/pipeline-source";
import type { RestCursor, RestIncremental, RestPagination, RestResource } from "./types";
import { asText, at, compareValues, later, originOf, query } from "./values";

/** A resource with its defaults applied, built once when the source is defined. */
export interface Plan {
  name: string;
  baseUrl: string;
  resource: RestResource;
  paginate: RestPagination;
  incremental: RestIncremental | undefined;
  /** asc + page or offset paging + no partitions: the watermark moves forward every page. */
  advancing: boolean;
}

const DEFAULT_SIZE = 100;

/** Records asked for per request: the strategy's size, never more than the page may hold. */
export function sizeOf(plan: Plan, recordsPerPage: number): number {
  const p = plan.paginate;
  const size = p.type === "none" ? DEFAULT_SIZE : (p.size ?? DEFAULT_SIZE);
  return Math.max(1, Math.min(size, recordsPerPage));
}

function fill(template: string, partition: string | undefined, encode: boolean): string {
  if (partition === undefined) return template;
  return template.split("{partition}").join(encode ? encodeURIComponent(partition) : partition);
}

/** The page-size pair, when the strategy names a size parameter. */
function sizePair(sizeParam: string | undefined, size: number): [string, string][] {
  return sizeParam ? [[sizeParam, String(size)]] : [];
}

/** `page`/`offset`: the position and the size, with each strategy's default names. */
function numberedPairs(
  p: Extract<RestPagination, { type: "page" | "offset" }>,
  cursor: RestCursor,
  size: number
): [string, string][] {
  const isPage = p.type === "page";
  const first = isPage ? (p.start ?? 1) : 0;
  return [
    [p.param ?? (isPage ? "page" : "offset"), String(cursor.page ?? first)],
    [p.sizeParam ?? (isPage ? "per_page" : "limit"), String(size)]
  ];
}

function pagingPairs(p: RestPagination, cursor: RestCursor, size: number): [string, string][] {
  switch (p.type) {
    case "page":
    case "offset":
      return numberedPairs(p, cursor, size);
    case "token": {
      const pairs = sizePair(p.sizeParam, size);
      if (cursor.token) pairs.push([p.param ?? "cursor", cursor.token]);
      return pairs;
    }
    case "next_url":
      return sizePair(p.sizeParam, size);
    default:
      return [];
  }
}

/** The URL of the next request for `cursor`. */
export function urlFor(plan: Plan, cursor: RestCursor, size: number): string {
  if (plan.paginate.type === "next_url" && cursor.token) return cursor.token;
  const partition = partitionOf(plan, cursor);
  const params: Record<string, string> = {};
  for (const [k, v] of Object.entries(plan.resource.params ?? {}))
    params[k] = fill(v, partition, false);
  const inc = plan.incremental;
  const since = sinceFor(plan, cursor);
  if (inc?.param && since !== undefined) {
    params[inc.param] = inc.toParam ? inc.toParam(since) : since;
  }
  for (const [k, v] of pagingPairs(plan.paginate, cursor, size)) params[k] = v;
  const path = fill(plan.resource.path, partition, true);
  return `${plan.baseUrl}${path.startsWith("/") ? "" : "/"}${path}${query(Object.entries(params))}`;
}

/**
 * The watermark for the partition `cursor` is on. A partition the stored
 * watermark does not cover (added to the end of the list since the last run)
 * starts from `incremental.initial`, so it gets its history.
 */
export function sinceFor(plan: Plan, cursor: RestCursor): string | undefined {
  const newPartition =
    plan.resource.partitions !== undefined &&
    cursor.covered !== undefined &&
    (cursor.part ?? 0) >= cursor.covered;
  return newPartition ? plan.incremental?.initial : cursor.since;
}

/** The partition `cursor` is on, or `undefined` for a resource without partitions. */
export function partitionOf(plan: Plan, cursor: RestCursor): string | undefined {
  return plan.resource.partitions?.values[cursor.part ?? 0];
}

/** What one response gave: its records, where to go next, and whether this partition is done. */
export interface Step {
  records: PipelineRecord[];
  next: RestCursor;
  done: boolean;
}

function recordsIn(plan: Plan, body: unknown): Record<string, unknown>[] {
  const found = at(body, plan.resource.records);
  if (found === undefined || found === null) return [];
  if (!Array.isArray(found)) {
    throw new PipelineSourceError(
      `the body's ${plan.resource.records ? `\`${plan.resource.records}\`` : "root"} is not an array of records`,
      "source_config"
    );
  }
  // airway's `decode_records` drops array items that are not objects; so does this.
  return found.filter(
    (r): r is Record<string, unknown> => typeof r === "object" && r !== null && !Array.isArray(r)
  );
}

/** desc order: drop what is older than the watermark, and say whether any was. */
function sinceFilter(
  inc: RestIncremental,
  since: string | undefined,
  raw: Record<string, unknown>[]
): { kept: Record<string, unknown>[]; older: boolean; top: string | undefined } {
  let top: string | undefined;
  let older = false;
  const kept = raw.filter((r) => {
    const value = asText(at(r, inc.field));
    if (value !== undefined && since !== undefined && compareValues(value, since) < 0) {
      older = true;
      return false;
    }
    top = later(top, value);
    return true;
  });
  return { kept, older, top };
}

function tokenNext(plan: Plan, body: unknown, path: string): string | undefined {
  const token = asText(at(body, path));
  if (token === undefined || plan.paginate.type !== "next_url") return token;
  if (originOf(token) !== originOf(plan.baseUrl)) {
    throw new PipelineSourceError(
      `the next-page URL is not on ${originOf(plan.baseUrl) ?? plan.baseUrl}; it is not followed, so the credential stays with the API`,
      "source_config"
    );
  }
  return token;
}

/** The `rel="next"` target of a `Link` header (RFC 8288), or `undefined`. */
export function linkNext(link: string): string | undefined {
  for (const [, target, params] of link.matchAll(/<([^>]*)>([^<]*)/g)) {
    const rel = /;\s*rel\s*=\s*(?:"([^"]*)"|([^\s;,]+))/i.exec(params);
    const names = (rel?.[1] ?? rel?.[2] ?? "").toLowerCase().split(/\s+/);
    if (names.includes("next")) return target;
  }
  return undefined;
}

/** `text` URL-decoded, or `undefined` when it is not valid percent-encoding. */
function decoded(text: string): string | undefined {
  try {
    return decodeURIComponent(text.replace(/\+/g, " "));
  } catch {
    return undefined;
  }
}

/** The value of query parameter `name` in `url`, decoded, or `undefined`. */
function paramOf(url: string, name: string): string | undefined {
  const search = url.split("#", 1)[0].split("?")[1] ?? "";
  for (const part of search.split("&")) {
    const [k, v = ""] = part.split("=", 2);
    if (decoded(k) === name) return decoded(v);
  }
  return undefined;
}

type PageStrategy = Extract<RestPagination, { type: "page" }>;

/**
 * `page` with `link`: the next page number is the one in the `Link` header's
 * `rel="next"` URL, and no `rel="next"` means done. A response with no `Link`
 * header at all, or a next URL with no later `param` (an endpoint paged by an
 * opaque cursor), gives `undefined`: the short-page rule, as before `link`. A
 * next URL on another origin stops the run, so the credential stays with the
 * API. The cursor keeps the number, not the URL, so it stays small and a
 * cursor stored before `link` resumes as it is.
 */
function linkPaged(
  plan: Plan,
  p: PageStrategy,
  cursor: RestCursor,
  headers: Record<string, string>
): { next: RestCursor; done: boolean } | undefined {
  const link = p.link ? headers.link : undefined;
  if (link === undefined) return undefined;
  const target = linkNext(link);
  if (target === undefined) return { next: cursor, done: true };
  if (originOf(target) !== originOf(plan.baseUrl)) {
    throw new PipelineSourceError(
      `the Link header's next page is not on ${originOf(plan.baseUrl) ?? plan.baseUrl}; it is not followed, so the credential stays with the API`,
      "source_config"
    );
  }
  const page = Number(paramOf(target, p.param ?? "page"));
  const later = Number.isInteger(page) && page > (cursor.page ?? p.start ?? 1);
  return later ? { next: { ...cursor, page }, done: false } : undefined;
}

/** The position after a response, by strategy, ignoring the watermark. */
function paged(
  plan: Plan,
  cursor: RestCursor,
  answer: { body: unknown; headers: Record<string, string> },
  count: number,
  size: number
): { next: RestCursor; done: boolean } {
  const p = plan.paginate;
  const body = answer.body;
  switch (p.type) {
    case "page":
      return (
        linkPaged(plan, p, cursor, answer.headers) ?? {
          next: { ...cursor, page: (cursor.page ?? p.start ?? 1) + 1 },
          done: count < size
        }
      );
    case "offset":
      return { next: { ...cursor, page: (cursor.page ?? 0) + count }, done: count < size };
    case "token":
    case "next_url": {
      const token = tokenNext(plan, body, p.path);
      return { next: { ...cursor, token }, done: token === undefined };
    }
    default:
      return { next: cursor, done: true };
  }
}

/**
 * asc + page or offset paging: move the watermark to the last record's value
 * and start at the first page again, so an item updated mid-run cannot shift
 * another one out of view. When the whole page shares one value, the watermark
 * cannot move, so go to the next page (or offset) instead.
 */
function advanced(plan: Plan, cursor: RestCursor, raw: Record<string, unknown>[], done: boolean) {
  const inc = plan.incremental as RestIncremental;
  const isPage = plan.paginate.type === "page";
  const start = plan.paginate.type === "page" ? (plan.paginate.start ?? 1) : 0;
  const last = asText(at(raw[raw.length - 1], inc.field));
  if (done) return { since: later(last, cursor.since) };
  if (last !== undefined && (cursor.since === undefined || compareValues(last, cursor.since) > 0)) {
    return { since: last, page: start };
  }
  return { since: cursor.since, page: (cursor.page ?? start) + (isPage ? 1 : raw.length) };
}

/** Read one response for `plan` at `cursor` (module docs). */
export function step(
  plan: Plan,
  cursor: RestCursor,
  answer: { body: unknown; headers: Record<string, string> },
  size: number
): Step {
  const raw = recordsIn(plan, answer.body);
  const inc = plan.incremental;
  const moved = paged(plan, cursor, answer, raw.length, size);
  if (inc === undefined) return { records: raw, ...moved };
  if (plan.advancing) {
    return {
      records: raw,
      next: { ...cursor, ...advanced(plan, cursor, raw, moved.done) },
      done: moved.done
    };
  }
  if (inc.order === "asc") {
    const top = raw.reduce<string | undefined>(
      (t, r) => later(t, asText(at(r, inc.field))),
      cursor.top
    );
    return { records: raw, next: { ...moved.next, top }, done: moved.done };
  }
  const { kept, older, top } = sinceFilter(inc, sinceFor(plan, cursor), raw);
  return {
    records: kept,
    next: { ...moved.next, top: later(cursor.top, top) },
    done: moved.done || older
  };
}
