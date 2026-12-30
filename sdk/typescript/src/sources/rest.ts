// `restSource`: a paginated REST API as pipeline source handlers.
//
// ```ts
// import { definePipelineSource } from "@oxy-hq/sdk/pipelines";
// import { restSource } from "@oxy-hq/sdk/sources";
//
// export default definePipelineSource({
//   timeoutSeconds: 300,
//   ...restSource({
//     baseUrl: "https://api.acme.com/v2",
//     auth: { env: "ACME_TOKEN" },
//     resources: {
//       orders: {
//         path: "/orders",
//         records: "data",
//         paginate: { type: "token", path: "meta.next", param: "after", sizeParam: "limit" },
//         incremental: { field: "updated_at", param: "updated_since", order: "asc" },
//       },
//     },
//   }),
// });
// ```
//
// Each host page makes up to `requestsPerPage` upstream requests, stopping
// early before the page could pass `limits.recordsPerPage`, before another
// response twice the size of the largest so far could pass `limits.pageBytes`,
// or near the deadline. One response is never split, so it must fit
// `pageBytes` alone: lower the strategy's `size` for very large records. The
// cursor is a position only (a page number, a token, a watermark), never
// accumulated data.

import type { OxyFunctionContext } from "../custom-app/function-context";
import {
  type PipelinePage,
  type PipelinePageInput,
  type PipelineRecord,
  utf8Length
} from "../custom-app/pipeline-source";
import { getJson } from "./http";
import { type Plan, partitionOf, sizeOf, step, urlFor } from "./paging";
import type { RestCursor, RestResource, RestSourceConfig, RestSourceHandlers } from "./types";
import { later, originOf } from "./values";

const DEFAULT_REQUESTS_PER_PAGE = 4;
const DEFAULT_OVERLAP_MS = 60_000;

function planOf(name: string, baseUrl: string, resource: RestResource): Plan {
  const paginate = resource.paginate ?? { type: "none" };
  const inc = resource.incremental;
  if (inc?.order === "asc" && !inc.param) {
    throw new Error(
      `restSource: resource \`${name}\` reads oldest first (order: "asc") with no \`param\` to filter by, so every run would read everything`
    );
  }
  if (inc && resource.partitions && !inc.fromClock) {
    throw new Error(
      `restSource: resource \`${name}\` has partitions and an incremental field; give \`incremental.fromClock\` so the next run starts from this run's clock`
    );
  }
  const numbered = paginate.type === "page" || paginate.type === "offset";
  const advancing = inc?.order === "asc" && numbered && !resource.partitions;
  return { name, baseUrl, resource, paginate, incremental: inc, advancing };
}

/** The cursor as stored, keeping only fields of the right type. */
function readCursor(value: unknown): RestCursor {
  if (typeof value !== "object" || value === null) return {};
  const c = value as Record<string, unknown>;
  const cursor: RestCursor = {};
  for (const key of ["since", "top", "token"] as const)
    if (typeof c[key] === "string") cursor[key] = c[key] as string;
  for (const key of ["page", "part", "started", "covered"] as const)
    if (typeof c[key] === "number" && Number.isFinite(c[key])) cursor[key] = c[key] as number;
  return cursor;
}

/** The cursor a run starts from: the stored watermark, or the first run's. */
function firstOfRun(plan: Plan, stored: RestCursor): RestCursor {
  const inc = plan.incremental;
  const since = stored.since ?? inc?.initial;
  const cursor: RestCursor = since !== undefined ? { since } : {};
  if (inc && plan.resource.partitions) {
    cursor.started = Date.now();
    if (stored.covered !== undefined) cursor.covered = stored.covered;
    else if (stored.since !== undefined) cursor.covered = plan.resource.partitions.values.length;
  }
  return cursor;
}

/**
 * A stored cursor is "mid-run" when it carries a position; a cursor of only a
 * watermark (`{ since }`) is where the last run ended, so this run starts over.
 */
function isMidRun(cursor: RestCursor): boolean {
  return (
    cursor.page !== undefined ||
    cursor.token !== undefined ||
    cursor.part !== undefined ||
    cursor.top !== undefined ||
    cursor.started !== undefined
  );
}

/** The cursor stored when the run is caught up: the next run's watermark, or `null`. */
function endOfRun(plan: Plan, cursor: RestCursor): RestCursor | null {
  const inc = plan.incremental;
  if (inc === undefined) return null;
  if (plan.resource.partitions && inc.fromClock) {
    const started = cursor.started ?? Date.now();
    return {
      since: inc.fromClock(started - (inc.overlapMs ?? DEFAULT_OVERLAP_MS)),
      covered: plan.resource.partitions.values.length
    };
  }
  const since = plan.advancing ? cursor.since : later(cursor.top, cursor.since);
  return since === undefined ? null : { since };
}

/** The cursor for the next partition, or `undefined` when there is none. */
function nextPartition(plan: Plan, cursor: RestCursor): RestCursor | undefined {
  const values = plan.resource.partitions?.values;
  const part = (cursor.part ?? 0) + 1;
  if (!values || part >= values.length) return undefined;
  const next: RestCursor = { part };
  if (cursor.since !== undefined) next.since = cursor.since;
  if (cursor.started !== undefined) next.started = cursor.started;
  if (cursor.covered !== undefined) next.covered = cursor.covered;
  return next;
}

function shaped(plan: Plan, records: PipelineRecord[], partition: string | undefined) {
  const key = plan.resource.partitions?.key;
  const map = plan.resource.map;
  const out: PipelineRecord[] = [];
  for (const record of records) {
    const withKey = key && partition !== undefined ? { ...record, [key]: partition } : record;
    const mapped = map ? map(withKey, { partition }) : withKey;
    if (mapped) out.push(mapped);
  }
  return out;
}

interface Budget {
  requests: number;
  bytes: number;
  /** The largest one response's records have been, in bytes. */
  largestBytes: number;
  slowestMs: number;
}

/** Whether another request fits this page (module docs). */
function roomFor(
  budget: Budget,
  records: number,
  size: number,
  input: PipelinePageInput<RestCursor>,
  maxRequests: number
): boolean {
  return (
    budget.requests < maxRequests &&
    records + size <= input.limits.recordsPerPage &&
    // The next response may be larger than any so far: leave room for twice the largest.
    budget.bytes + budget.largestBytes * 2 <= input.limits.pageBytes &&
    input.timeLeft() > budget.slowestMs * 2 + 1000
  );
}

async function pull(
  ctx: OxyFunctionContext,
  config: RestSourceConfig,
  plan: Plan,
  input: PipelinePageInput<RestCursor>
): Promise<PipelinePage> {
  const stored = readCursor(input.cursor);
  let cursor = isMidRun(stored) ? stored : firstOfRun(plan, stored);
  const size = sizeOf(plan, input.limits.recordsPerPage);
  const maxRequests = Math.max(1, config.requestsPerPage ?? DEFAULT_REQUESTS_PER_PAGE);
  const records: PipelineRecord[] = [];
  const budget: Budget = { requests: 0, bytes: 0, largestBytes: 0, slowestMs: 0 };
  const partitions = plan.resource.partitions?.values;
  do {
    if (partitions && (cursor.part ?? 0) >= partitions.length) {
      return { records, cursor: endOfRun(plan, cursor), hasMore: false };
    }
    const began = Date.now();
    const answer = await getJson(ctx, config, plan.name, urlFor(plan, cursor, size), () =>
      input.timeLeft()
    );
    budget.slowestMs = Math.max(budget.slowestMs, Date.now() - began);
    budget.requests++;
    const got = step(plan, cursor, answer, size);
    const batch = shaped(plan, got.records, partitionOf(plan, cursor));
    for (const record of batch) records.push(record);
    const batchBytes = utf8Length(JSON.stringify(batch));
    budget.bytes += batchBytes;
    budget.largestBytes = Math.max(budget.largestBytes, batchBytes);
    if (!got.done) cursor = got.next;
    else {
      const next = nextPartition(plan, got.next);
      if (next === undefined) return { records, cursor: endOfRun(plan, got.next), hasMore: false };
      cursor = next;
    }
  } while (roomFor(budget, records.length, size, input, maxRequests));
  return { records, cursor, hasMore: true };
}

/**
 * Pipeline source handlers for a REST API: one per resource, for
 * `definePipelineSource({ ...restSource(config) })` (module docs). A
 * configuration mistake throws here, when the function loads.
 */
export function restSource(config: RestSourceConfig): RestSourceHandlers {
  const baseUrl = config.baseUrl.replace(/\/+$/, "");
  if (originOf(baseUrl) === undefined) {
    throw new Error(
      `restSource: baseUrl must be an absolute http(s) URL, got \`${config.baseUrl}\``
    );
  }
  const resolved = { ...config, baseUrl };
  const resources: RestSourceHandlers["resources"] = {};
  for (const [name, resource] of Object.entries(config.resources)) {
    const plan = planOf(name, baseUrl, resource);
    resources[name] = (ctx, input) => pull(ctx, resolved, plan, input);
  }
  return { resources };
}
