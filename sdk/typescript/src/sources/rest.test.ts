// `restSource` driven the way the host drives it (`runPipelineSource`), against a
// mocked `ctx.fetch`: nothing reaches the network.

import { afterEach, describe, expect, it, vi } from "vitest";
import { definePipelineSource, utf8Length } from "../custom-app/pipeline-source";
import { createTestContext } from "../testing/context";
import { retryAfterMs } from "./http";
import { linkNext } from "./paging";
import { restSource } from "./rest";
import type { RestSourceConfig } from "./types";
import { compareValues, withParam } from "./values";

const manifest = {
  schemaVersion: 2,
  slug: "acme-pull",
  functions: { pull: { pipelineSource: true, timeoutSeconds: 300 } }
};

const BASE = "https://api.acme.test/v1";

function setup(
  config: Omit<RestSourceConfig, "baseUrl"> & { baseUrl?: string },
  sleep?: (ms: number) => Promise<void>
) {
  const t = createTestContext(manifest, {
    function: "pull",
    env: { ACME_TOKEN: "tok-secret" },
    sleep
  });
  const handler = definePipelineSource({
    timeoutSeconds: 300,
    ...restSource({ baseUrl: BASE, auth: { env: "ACME_TOKEN" }, ...config })
  });
  return { t, handler };
}

/** Query parameters of a URL, as a plain object. */
function paramsOf(url: string): Record<string, string> {
  const search = url.split("?")[1] ?? "";
  return Object.fromEntries(
    search
      .split("&")
      .filter(Boolean)
      .map((p) => p.split("=").map(decodeURIComponent) as [string, string])
  );
}

const items = <T extends object = object>(
  from: number,
  n: number,
  extra: (i: number) => T = () => ({}) as T
) => Array.from({ length: n }, (_, i) => ({ id: from + i, ...extra(from + i) }));

describe("restSource paging", () => {
  it("follows page numbers until a short page, sending the credential as a bearer header", async () => {
    const { t, handler } = setup({
      requestsPerPage: 1,
      resources: {
        orders: { path: "/orders", records: "data", paginate: { type: "page", size: 2 } }
      }
    });
    t.state.fetch.on(/\/orders/, (url) => {
      const page = Number(paramsOf(url).page);
      return { body: JSON.stringify({ data: items((page - 1) * 2, page < 3 ? 2 : 1) }) };
    });
    const run = await t.runPipelineSource(handler, { resource: "orders" });
    expect(run.failure).toBeUndefined();
    expect(run.records.map((r) => r.id)).toEqual([0, 1, 2, 3, 4]);
    expect(run.pages.map((p) => p.cursor)).toEqual([{ page: 2 }, { page: 3 }, null]);
    const sent = t.state.fetch.received;
    expect(sent.map((r) => paramsOf(r.url))).toEqual([
      { page: "1", per_page: "2" },
      { page: "2", per_page: "2" },
      { page: "3", per_page: "2" }
    ]);
    expect((sent[0].init.headers as Record<string, string>).Authorization).toBe(
      "Bearer tok-secret"
    );
    // The token never lands in a cursor.
    expect(JSON.stringify(run.pages.map((p) => p.cursor))).not.toContain("tok-secret");
  });

  it("makes several requests per host page while they fit, and never more than recordsPerPage", async () => {
    const { t, handler } = setup({
      resources: { orders: { path: "/orders", paginate: { type: "offset", size: 50 } } }
    });
    t.state.fetch.on(/\/orders/, (url) => {
      const offset = Number(paramsOf(url).offset);
      return { body: JSON.stringify(items(offset, offset < 250 ? 50 : 10)) };
    });
    const run = await t.runPipelineSource(handler, {
      resource: "orders",
      limits: { recordsPerPage: 120 }
    });
    expect(run.failure).toBeUndefined();
    expect(run.records).toHaveLength(260);
    expect(run.pages.map((p) => p.records.length)).toEqual([100, 100, 60]);
    expect(Math.max(...run.pages.map((p) => p.records.length))).toBeLessThanOrEqual(120);
  });

  it("follows a body token and stops when it is empty", async () => {
    const { t, handler } = setup({
      requestsPerPage: 1,
      resources: {
        users: {
          path: "/users",
          records: "members",
          paginate: {
            type: "token",
            path: "meta.next",
            param: "after",
            sizeParam: "limit",
            size: 2
          }
        }
      }
    });
    t.state.fetch.on(/\/users/, (url) => {
      const after = paramsOf(url).after;
      return after === "t1"
        ? { body: JSON.stringify({ members: items(2, 1), meta: { next: "" } }) }
        : { body: JSON.stringify({ members: items(0, 2), meta: { next: "t1" } }) };
    });
    const run = await t.runPipelineSource(handler, { resource: "users" });
    expect(run.records.map((r) => r.id)).toEqual([0, 1, 2]);
    expect(run.pages.map((p) => p.cursor)).toEqual([{ token: "t1" }, null]);
  });

  it("follows a next URL on the same origin and refuses one elsewhere", async () => {
    const { t, handler } = setup({
      requestsPerPage: 1,
      resources: {
        events: {
          path: "/events",
          records: "data",
          paginate: { type: "next_url", path: "paging.next" }
        }
      }
    });
    t.state.fetch.on(`${BASE}/events`, {
      body: JSON.stringify({ data: items(0, 1), paging: { next: `${BASE}/events?after=x` } })
    });
    t.state.fetch.on(`${BASE}/events?after=x`, {
      body: JSON.stringify({ data: items(1, 1), paging: { next: "https://evil.test/steal" } })
    });
    const run = await t.runPipelineSource(handler, { resource: "events" });
    expect(run.records.map((r) => r.id)).toEqual([0]);
    expect(run.failure?.code).toBe("source_page_invalid");
    expect(run.failure?.retryable).toBe(false);
    expect(run.failure?.message).toContain("not on https://api.acme.test");
    expect(t.state.fetch.received.map((r) => r.url)).not.toContain("https://evil.test/steal");
  });
});

describe("restSource incremental", () => {
  const updated = (i: number) => ({
    updated_at: `2026-01-0${Math.min(9, 1 + Math.floor(i / 2))}T00:00:00Z`
  });

  it("asc: moves the watermark every page and resumes a later run from the stored one", async () => {
    const { t, handler } = setup({
      requestsPerPage: 1,
      resources: {
        issues: {
          path: "/issues",
          paginate: { type: "page", size: 2 },
          incremental: { field: "updated_at", param: "since", order: "asc" }
        }
      }
    });
    // Two records per day, from day 1; the API returns what is at or after `since`.
    const all = items(0, 5, updated);
    t.state.fetch.on(/\/issues/, (url) => {
      const { since, page } = paramsOf(url);
      const after = all.filter((r) => !since || compareValues(r.updated_at, since) >= 0);
      const n = Number(page);
      return { body: JSON.stringify(after.slice((n - 1) * 2, n * 2)) };
    });
    const run = await t.runPipelineSource(handler, { resource: "issues" });
    expect(run.failure).toBeUndefined();
    expect(run.done).toBe(true);
    expect(new Set(run.records.map((r) => r.id))).toEqual(new Set([0, 1, 2, 3, 4]));
    expect(run.cursor).toEqual({ since: "2026-01-03T00:00:00Z" });

    // The next run starts from the stored watermark, not from the beginning.
    t.state.fetch.received.length = 0;
    const next = await t.runPipelineSource(handler, { resource: "issues", cursor: run.cursor });
    expect(paramsOf(t.state.fetch.received[0].url)).toMatchObject({
      since: "2026-01-03T00:00:00Z",
      page: "1"
    });
    expect(next.records.map((r) => r.id)).toEqual([4]);
  });

  it("asc: a full page sharing one timestamp goes to the next page instead of looping", async () => {
    const { t, handler } = setup({
      requestsPerPage: 1,
      resources: {
        issues: {
          path: "/issues",
          paginate: { type: "page", size: 2 },
          incremental: {
            field: "updated_at",
            param: "since",
            order: "asc",
            initial: "2026-01-01T00:00:00Z"
          }
        }
      }
    });
    const same = items(0, 3, () => ({ updated_at: "2026-01-01T00:00:00Z" }));
    t.state.fetch.on(/\/issues/, (url) => {
      const n = Number(paramsOf(url).page);
      return { body: JSON.stringify(same.slice((n - 1) * 2, n * 2)) };
    });
    const run = await t.runPipelineSource(handler, { resource: "issues", maxPages: 10 });
    expect(run.done).toBe(true);
    expect(run.records.map((r) => r.id)).toEqual([0, 1, 2]);
    expect(run.pages[0].cursor).toEqual({ since: "2026-01-01T00:00:00Z", page: 2 });
  });

  it("asc with offset paging: an item updated mid-run cannot shift another out of view", async () => {
    const { t, handler } = setup({
      requestsPerPage: 1,
      resources: {
        issues: {
          path: "/issues",
          paginate: { type: "offset", size: 2 },
          incremental: { field: "updated_at", param: "since", order: "asc" }
        }
      }
    });
    // Six items, a day apart; after the first request, item 0 is updated to the newest.
    const all = items(0, 6, (i) => ({ updated_at: `2026-01-0${i + 1}T00:00:00Z` }));
    let calls = 0;
    t.state.fetch.on(/\/issues/, (url) => {
      calls++;
      if (calls === 2) all[0].updated_at = "2026-01-09T00:00:00Z";
      const { since, offset } = paramsOf(url);
      const after = all
        .filter((r) => !since || compareValues(r.updated_at, since) >= 0)
        .sort((a, b) => compareValues(a.updated_at, b.updated_at));
      return { body: JSON.stringify(after.slice(Number(offset), Number(offset) + 2)) };
    });
    const run = await t.runPipelineSource(handler, { resource: "issues", maxPages: 20 });
    expect(run.done).toBe(true);
    expect(new Set(run.records.map((r) => r.id))).toEqual(new Set([0, 1, 2, 3, 4, 5]));
    expect(run.pages[0].cursor).toEqual({ since: "2026-01-02T00:00:00Z", page: 0 });
  });

  it("desc: stops at the first record older than the watermark and stores the newest seen", async () => {
    const { t, handler } = setup({
      requestsPerPage: 1,
      resources: {
        pulls: {
          path: "/pulls",
          paginate: { type: "page", size: 2 },
          incremental: { field: "updated_at", order: "desc" }
        }
      }
    });
    const newestFirst = items(0, 6, (i) => ({ updated_at: `2026-02-0${9 - i}T00:00:00Z` }));
    t.state.fetch.on(/\/pulls/, (url) => {
      const n = Number(paramsOf(url).page);
      return { body: JSON.stringify(newestFirst.slice((n - 1) * 2, n * 2)) };
    });
    const run = await t.runPipelineSource(handler, {
      resource: "pulls",
      cursor: { since: "2026-02-06T00:00:00Z" }
    });
    expect(run.records.map((r) => r.updated_at)).toEqual([
      "2026-02-09T00:00:00Z",
      "2026-02-08T00:00:00Z",
      "2026-02-07T00:00:00Z",
      "2026-02-06T00:00:00Z"
    ]);
    expect(run.cursor).toEqual({ since: "2026-02-09T00:00:00Z" });
    expect(t.state.fetch.received).toHaveLength(3);
  });

  it("keeps every cursor a few dozen bytes, however many pages it reads", async () => {
    const { t, handler } = setup({
      requestsPerPage: 1,
      resources: {
        pulls: {
          path: "/pulls",
          paginate: { type: "page", size: 100 },
          incremental: { field: "updated_at", order: "desc" }
        }
      }
    });
    t.state.fetch.on(/\/pulls/, (url) => {
      const n = Number(paramsOf(url).page);
      const rows =
        n <= 40
          ? items((n - 1) * 100, 100, (i) => ({
              updated_at: new Date(Date.UTC(2026, 0, 1) - i * 1000).toISOString()
            }))
          : [];
      return { body: JSON.stringify(rows) };
    });
    const run = await t.runPipelineSource(handler, {
      resource: "pulls",
      limits: { cursorBytes: 256 }
    });
    expect(run.failure).toBeUndefined();
    expect(run.records).toHaveLength(4000);
    const sizes = run.pages.map((p) => utf8Length(JSON.stringify(p.cursor)));
    expect(Math.max(...sizes)).toBeLessThan(100);
  });
});

describe("restSource page budget", () => {
  it("stops before another response could take the page past pageBytes", async () => {
    const { t, handler } = setup({
      requestsPerPage: 10,
      resources: { docs: { path: "/docs", paginate: { type: "page", size: 10 } } }
    });
    const big = "x".repeat(1000);
    t.state.fetch.on(/\/docs/, (url) => {
      const n = Number(paramsOf(url).page);
      // Responses grow: 10 KB, then 20 KB, then 30 KB...
      return {
        body: JSON.stringify(n <= 6 ? items((n - 1) * 10, 10, () => ({ big: big.repeat(n) })) : [])
      };
    });
    const run = await t.runPipelineSource(handler, {
      resource: "docs",
      limits: { pageBytes: 100_000 }
    });
    expect(run.failure).toBeUndefined();
    expect(run.records).toHaveLength(60);
    for (const page of run.pages)
      expect(utf8Length(JSON.stringify(page.records))).toBeLessThanOrEqual(100_000);
  });
});

describe("restSource errors", () => {
  const source = () =>
    setup({ resources: { orders: { path: "/orders", paginate: { type: "page" } } } });

  it("throws a 429 so the host retries it", async () => {
    const { t, handler } = source();
    t.state.fetch.on(/\/orders/, { status: 429, body: '{"message":"slow down"}' });
    const run = await t.runPipelineSource(handler, { resource: "orders" });
    expect(run.failure).toMatchObject({ code: "source_failed", retryable: true });
    expect(run.failure?.message).toContain("GET /v1/orders answered 429");
  });

  it("throws a 503 so the host retries it", async () => {
    const { t, handler } = source();
    t.state.fetch.on(/\/orders/, { status: 503, body: "upstream down" });
    const run = await t.runPipelineSource(handler, { resource: "orders" });
    expect(run.failure).toMatchObject({ code: "source_failed", retryable: true });
  });

  it("refuses a 401 without a retry, naming the status and never the token", async () => {
    const { t, handler } = source();
    t.state.fetch.on(/\/orders/, { status: 401, body: '{"message":"Bad credentials"}' });
    const run = await t.runPipelineSource(handler, { resource: "orders" });
    expect(run.failure).toMatchObject({ code: "source_page_invalid", retryable: false });
    expect(run.failure?.message).toContain("source_unauthorized");
    expect(run.failure?.message).toContain("answered 401");
    expect(JSON.stringify(run.failure)).not.toContain("tok-secret");
  });

  it("refuses a 404 without a retry", async () => {
    const { t, handler } = source();
    t.state.fetch.on(/\/orders/, { status: 404, body: "{}" });
    const run = await t.runPipelineSource(handler, { resource: "orders" });
    expect(run.failure).toMatchObject({ retryable: false });
    expect(run.failure?.message).toContain("source_http_error");
  });

  it("refuses a missing secret without a request", async () => {
    const t = createTestContext(manifest, { function: "pull" });
    const handler = definePipelineSource({
      ...restSource({
        baseUrl: BASE,
        auth: { env: "ACME_TOKEN" },
        resources: { orders: { path: "/orders" } }
      })
    });
    const run = await t.runPipelineSource(handler, { resource: "orders" });
    expect(run.failure?.retryable).toBe(false);
    expect(run.failure?.message).toContain("ctx.env.ACME_TOKEN is not set");
    expect(t.state.fetch.received).toHaveLength(0);
  });

  it("sends a query-parameter credential and leaves it out of messages", async () => {
    const t = createTestContext(manifest, { function: "pull", env: { ACME_TOKEN: "k-123" } });
    const handler = definePipelineSource({
      ...restSource({
        baseUrl: BASE,
        auth: { env: "ACME_TOKEN", query: "api_key" },
        resources: { orders: { path: "/orders" } }
      })
    });
    t.state.fetch.on(/\/orders/, { status: 400, body: "bad" });
    const run = await t.runPipelineSource(handler, { resource: "orders" });
    expect(paramsOf(t.state.fetch.received[0].url).api_key).toBe("k-123");
    expect(JSON.stringify(run.failure)).not.toContain("k-123");
  });

  it("refuses a configuration mistake when the source is defined", () => {
    expect(() => restSource({ baseUrl: "api.acme.test", resources: {} })).toThrow(/absolute http/);
    expect(() =>
      restSource({
        baseUrl: BASE,
        resources: { a: { path: "/a", incremental: { field: "x", order: "asc" } } }
      })
    ).toThrow(/no `param`/);
    expect(() =>
      restSource({
        baseUrl: BASE,
        resources: {
          a: {
            path: "/a/{partition}",
            partitions: { values: ["1"], key: "k" },
            incremental: { field: "x", order: "desc" }
          }
        }
      })
    ).toThrow(/fromClock/);
  });
});

describe("withParam", () => {
  it("replaces a parameter a URL already has", () => {
    expect(withParam("https://a.test/x?k=1&b=2#h", "k", "a b")).toBe(
      "https://a.test/x?b=2&k=a%20b"
    );
  });
});

describe("restSource Retry-After", () => {
  // `ctx.sleep` stands in for the wait: nothing here waits for real.
  const source = (sleep: (ms: number) => Promise<void> = async () => {}) =>
    setup({ resources: { orders: { path: "/orders", paginate: { type: "page" } } } }, sleep);

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  /** 429 with `retryAfter` on the first call, then a page of one record. */
  function limitedOnce(t: ReturnType<typeof source>["t"], status: number, retryAfter: string) {
    let calls = 0;
    t.state.fetch.on(/\/orders/, () =>
      calls++ === 0
        ? { status, body: '{"message":"slow down"}', headers: { "Retry-After": retryAfter } }
        : { body: JSON.stringify([{ id: 1 }]) }
    );
  }

  it("waits out a 429's Retry-After with ctx.sleep and retries once inside the page", async () => {
    const { t, handler } = source();
    limitedOnce(t, 429, "2");
    const run = await t.runPipelineSource(handler, { resource: "orders" });
    expect(run.failure).toBeUndefined();
    expect(run.records.map((r) => r.id)).toEqual([1]);
    expect(t.state.fetch.received).toHaveLength(2);
    expect(t.state.sleeps).toEqual([2000]);
  });

  it("throws RetryableSourceError at once when ctx.sleep refuses the wait", async () => {
    const { t, handler } = source(async (ms) => {
      throw new Error(`ctx.sleep: ${ms} ms would end past the run's deadline`);
    });
    limitedOnce(t, 429, "2");
    const run = await t.runPipelineSource(handler, { resource: "orders" });
    expect(run.failure).toMatchObject({ code: "source_failed", retryable: true });
    expect(run.failure?.message).toContain("Retry-After: 2");
    expect(t.state.fetch.received).toHaveLength(1);
  });

  it("falls back to setTimeout on a context without ctx.sleep (an older server)", async () => {
    const { t, handler } = source();
    delete (t.ctx as { sleep?: unknown }).sleep;
    limitedOnce(t, 429, "0");
    const run = await t.runPipelineSource(handler, { resource: "orders" });
    expect(run.failure).toBeUndefined();
    expect(t.state.fetch.received).toHaveLength(2);
    expect(t.state.sleeps).toEqual([]);
  });

  it("does the same for a 503, and retries only once", async () => {
    const { t, handler } = source();
    t.state.fetch.on(/\/orders/, {
      status: 503,
      body: "down",
      headers: { "retry-after": "0" }
    });
    const run = await t.runPipelineSource(handler, { resource: "orders" });
    expect(run.failure).toMatchObject({ code: "source_failed", retryable: true });
    expect(t.state.fetch.received).toHaveLength(2);
  });

  it("throws RetryableSourceError at once when the wait does not fit timeLeft", async () => {
    const { t, handler } = source();
    limitedOnce(t, 429, "3600");
    const run = await t.runPipelineSource(handler, { resource: "orders" });
    expect(run.failure).toMatchObject({ code: "source_failed", retryable: true });
    expect(run.failure?.message).toContain("Retry-After: 3600");
    expect(t.state.fetch.received).toHaveLength(1);
  });

  it("throws at once with neither ctx.sleep nor setTimeout (an older server's isolate)", async () => {
    const { t, handler } = source();
    delete (t.ctx as { sleep?: unknown }).sleep;
    limitedOnce(t, 429, "0");
    vi.stubGlobal("setTimeout", undefined);
    const run = await t.runPipelineSource(handler, { resource: "orders" });
    vi.unstubAllGlobals();
    expect(run.failure).toMatchObject({ code: "source_failed", retryable: true });
    expect(t.state.fetch.received).toHaveLength(1);
  });

  it("does not wait on other statuses", async () => {
    const { t, handler } = source();
    limitedOnce(t, 500, "0");
    const run = await t.runPipelineSource(handler, { resource: "orders" });
    expect(run.failure).toMatchObject({ retryable: true });
    expect(t.state.fetch.received).toHaveLength(1);
  });

  it("reads delta-seconds and HTTP-dates", () => {
    const now = Date.parse("2026-12-30T10:00:00Z");
    expect(retryAfterMs("7", now)).toBe(7000);
    expect(retryAfterMs(" 0 ", now)).toBe(0);
    expect(retryAfterMs("Wed, 30 Dec 2026 10:00:05 GMT", now)).toBe(5000);
    expect(retryAfterMs("Wed, 30 Dec 2026 09:00:00 GMT", now)).toBe(0);
    expect(retryAfterMs("soon", now)).toBeUndefined();
    expect(retryAfterMs(undefined, now)).toBeUndefined();
  });
});

describe("linkNext", () => {
  it("finds rel=next among several links and rel values", () => {
    expect(
      linkNext('<https://a.test/x?page=1>; rel="prev", <https://a.test/x?page=3>; rel="next"')
    ).toBe("https://a.test/x?page=3");
    expect(linkNext('<https://a.test/x?page=3>; rel="next last"')).toBe("https://a.test/x?page=3");
    expect(linkNext("<https://a.test/x?page=3>; rel=next")).toBe("https://a.test/x?page=3");
    expect(linkNext('<https://a.test/x?page=9>; rel="last"')).toBeUndefined();
    expect(linkNext("")).toBeUndefined();
  });
});
