// `definePipelineSource` driven the way the host drives it, through
// `t.runPipelineSource` (`testing/pipeline-source.ts`): pages, the cursor
// between them, the limits, and every refusal the host does not retry.

import { describe, expect, it } from "vitest";
import { createTestContext } from "../testing/context";
import { runPipelineSource } from "../testing/pipeline-source";
import {
  CEILING_PIPELINE_PAGE_LIMITS,
  checkPipelinePage,
  DEFAULT_PIPELINE_PAGE_LIMITS,
  definePipelineSource,
  enforcedPipelineLimits,
  type PipelinePageInput,
  PipelineSourceError,
  resolvePipelineLimits,
  utf8Length
} from "./pipeline-source";

const manifest = {
  schemaVersion: 2,
  slug: "acme-pulls",
  functions: { "pull-acme": { pipelineSource: true, timeoutSeconds: 300 } }
};

const test = () => createTestContext(manifest, { function: "pull-acme" });

/** Two records a page from `{ at }`, three pages in all. */
const issues = definePipelineSource({
  timeoutSeconds: 300,
  resources: {
    issues: async (_ctx, { resource, cursor }: PipelinePageInput<{ at: number }>) => {
      const at = cursor?.at ?? 0;
      return {
        records: [0, 1].map((i) => ({ id: at + i, resource })),
        cursor: { at: at + 2 },
        hasMore: at + 2 < 6
      };
    }
  }
});

/** A handler that hands back whatever `make` returns, seeing what it was given. */
function returning(make: (input: PipelinePageInput) => unknown, seen: PipelinePageInput[] = []) {
  return definePipelineSource({
    timeoutSeconds: 300,
    resources: {
      items: (_ctx, input) => {
        seen.push(input);
        return make(input) as never;
      }
    }
  });
}

describe("definePipelineSource", () => {
  it("pulls every page, carrying each page's cursor into the next call", async () => {
    const run = await test().runPipelineSource(issues, { resource: "issues" });
    expect(run.failure).toBeUndefined();
    expect(run.done).toBe(true);
    expect(run.pages.map((p) => [p.from, p.cursor, p.hasMore])).toEqual([
      [null, { at: 2 }, true],
      [{ at: 2 }, { at: 4 }, true],
      [{ at: 4 }, { at: 6 }, false]
    ]);
    expect(run.records.map((r) => r.id)).toEqual([0, 1, 2, 3, 4, 5]);
    expect(run.cursor).toEqual({ at: 6 });
  });

  it("starts from a stored cursor and stops at maxPages", async () => {
    const run = await test().runPipelineSource(issues, {
      resource: "issues",
      cursor: { at: 2 },
      maxPages: 1
    });
    expect(run.pages).toHaveLength(1);
    expect(run.records.map((r) => r.id)).toEqual([2, 3]);
    expect(run.done).toBe(false);
    expect(run.cursor).toEqual({ at: 4 });
  });

  it("answers the host's wire shape, with an absent cursor sent as null", async () => {
    const handler = returning(() => ({ records: [{ id: 1 }], hasMore: false }));
    const res = await handler(
      { method: "POST", headers: {}, body: JSON.stringify({ resource: "items", cursor: null }) },
      test().ctx
    );
    expect(res.status).toBe(200);
    expect(await res.json()).toEqual({ records: [{ id: 1 }], cursor: null, hasMore: false });
  });

  it("gives the handler the request's limits, and the defaults for any it lacks", async () => {
    const seen: PipelinePageInput[] = [];
    const handler = returning(() => ({ records: [], hasMore: false }), seen);
    const t = test();
    await t.runPipelineSource(handler, { resource: "items", limits: null });
    await t.runPipelineSource(handler, { resource: "items", limits: { recordsPerPage: 100 } });
    expect(seen[0].limits).toEqual(DEFAULT_PIPELINE_PAGE_LIMITS);
    expect(seen[1].limits).toEqual({ ...DEFAULT_PIPELINE_PAGE_LIMITS, recordsPerPage: 100 });
    expect(resolvePipelineLimits({ recordsPerPage: -1, pageBytes: "x", cursorBytes: 10 })).toEqual({
      ...DEFAULT_PIPELINE_PAGE_LIMITS,
      cursorBytes: 10
    });
  });

  it("with no limits in the request, refuses only past the ceiling and leaves the rest to the host", async () => {
    const rows = (n: number) => Array.from({ length: n }, (_, i) => ({ i }));
    // A pipeline that raised recordsPerPage to 10,000 on a host that does not send limits.
    const raised = await test().runPipelineSource(
      returning(() => ({ records: rows(6000), hasMore: false })),
      { resource: "items", limits: null, hostLimits: { recordsPerPage: 10_000 } }
    );
    expect(raised.failure).toBeUndefined();
    expect(raised.records).toHaveLength(6000);
    // Past the ceiling no pipeline accepts it, so the SDK refuses it, not retried.
    const over = await test().runPipelineSource(
      returning(() => ({ records: rows(25_001), hasMore: false })),
      { resource: "items", limits: null, hostLimits: { recordsPerPage: 25_000 } }
    );
    expect(over.failure).toMatchObject({ code: "source_page_invalid", retryable: false });
    expect(over.failure?.message).toContain("the limit is 25000 (limits.recordsPerPage)");
    expect(enforcedPipelineLimits(undefined)).toEqual(CEILING_PIPELINE_PAGE_LIMITS);
    expect(enforcedPipelineLimits({ pageBytes: 10 })).toEqual({
      ...CEILING_PIPELINE_PAGE_LIMITS,
      pageBytes: 10
    });
  });

  it("gives the handler a deadline a margin before the timeout", async () => {
    const seen: PipelinePageInput[] = [];
    const before = Date.now();
    await test().runPipelineSource(
      returning(() => ({ records: [], hasMore: false }), seen),
      { resource: "items" }
    );
    const after = Date.now();
    expect(seen[0].deadline).toBeGreaterThanOrEqual(before + 270_000);
    expect(seen[0].deadline).toBeLessThanOrEqual(after + 270_000);
    expect(seen[0].timeLeft()).toBeLessThanOrEqual(270_000);
    expect(seen[0].timeLeft()).toBeGreaterThan(260_000);

    const short: PipelinePageInput[] = [];
    const defaulted = definePipelineSource({
      resources: {
        items: (_c, input) => {
          short.push(input);
          return { records: [], hasMore: false };
        }
      }
    });
    await test().runPipelineSource(defaulted, { resource: "items" });
    // No timeoutSeconds: the host's 10 s default, less 1 s.
    expect(short[0].timeLeft()).toBeLessThanOrEqual(9_000);
    expect(short[0].timeLeft()).toBeGreaterThan(8_000);
  });

  it("refuses a resource it has no handler for, without a retry, naming the declared ones", async () => {
    const run = await test().runPipelineSource(issues, { resource: "comments" });
    expect(run.pages).toEqual([]);
    expect(run.failure).toMatchObject({
      code: "source_page_invalid",
      retryable: false,
      status: 200
    });
    expect(run.failure?.message).toContain(
      "resource_unknown: resource `comments` has no handler in definePipelineSource; it declares `issues`"
    );
    expect(run.failure?.body).toMatchObject({ error: { code: "resource_unknown" } });
  });

  it("puts the refusal where the host's parse error quotes it", async () => {
    const res = await issues(
      { method: "POST", headers: {}, body: JSON.stringify({ resource: "nope", cursor: null }) },
      test().ctx
    );
    const raw = await res.text();
    // `records` first, a string: serde fails on it, `invalid type: string "…"`.
    expect(raw.startsWith('{"records":"resource_unknown: ')).toBe(true);
    expect(JSON.parse(raw).records.length).toBeLessThanOrEqual(185);
  });

  it("refuses a body that is not a page request", async () => {
    for (const body of ["", "[]", '{"cursor":null}']) {
      const res = await issues({ method: "POST", headers: {}, body }, test().ctx);
      expect(res.status).toBe(200);
      expect((await res.json()).error.code).toBe("source_request_invalid");
    }
  });

  it("refuses a record that is not an object", async () => {
    for (const bad of [null, 7, "x", [1], new Date(0)]) {
      const run = await test().runPipelineSource(
        returning(() => ({ records: [{ id: 1 }, bad], hasMore: false })),
        { resource: "items" }
      );
      expect(run.failure?.code).toBe("source_page_invalid");
      expect(run.failure?.message).toContain("record_not_object: resource `items`: record 1 is");
    }
  });

  it("refuses a record JSON cannot hold, rather than throwing into a retry", async () => {
    const run = await test().runPipelineSource(
      returning(() => ({ records: [{ n: 1n }], hasMore: false })),
      { resource: "items" }
    );
    expect(run.failure).toMatchObject({ code: "source_page_invalid", retryable: false });
    expect(run.failure?.message).toContain(
      "record_not_object: resource `items`: record 0 is not JSON"
    );
  });

  it("keeps a long refusal inside what the run record holds", async () => {
    const many = definePipelineSource({
      resources: Object.fromEntries(
        Array.from({ length: 40 }, (_, i) => [
          `resource_${i}`,
          () => ({ records: [], hasMore: false })
        ])
      )
    });
    const res = await many(
      { method: "POST", headers: {}, body: JSON.stringify({ resource: "nope", cursor: null }) },
      test().ctx
    );
    const { records } = await res.json();
    expect(records).toHaveLength(185);
    expect(records.endsWith("…")).toBe(true);
    // The host's prefix and serde's `invalid type: string "` leave 191 of the record's 300.
    const recorded = `the source must return { records: [...], cursor, hasMore }; its answer does not parse: invalid type: string "${records}`;
    expect(recorded.length).toBeLessThanOrEqual(300);
  });

  it("refuses a page over recordsPerPage, naming the limit", async () => {
    const run = await test().runPipelineSource(
      returning(() => ({ records: [{ a: 1 }, { a: 2 }, { a: 3 }], hasMore: false })),
      { resource: "items", limits: { recordsPerPage: 2 } }
    );
    expect(run.failure?.message).toContain(
      "page_too_large: resource `items` returned 3 records in one page; the limit is 2 (limits.recordsPerPage)"
    );
  });

  it("refuses a page over pageBytes, counted as the host counts it", async () => {
    // [{"a":"é"},{"a":"é"}]: each record 10 bytes in UTF-8, a comma, two brackets = 23.
    const records = [{ a: "é" }, { a: "é" }];
    const at = (pageBytes: number) =>
      test().runPipelineSource(
        returning(() => ({ records, hasMore: false })),
        {
          resource: "items",
          limits: { pageBytes }
        }
      );
    expect((await at(23)).failure).toBeUndefined();
    const over = await at(22);
    expect(over.failure?.message).toContain(
      "page_too_large: resource `items` returned a 23 byte page; the limit is 22 bytes (limits.pageBytes)"
    );
  });

  it("refuses a cursor over cursorBytes, naming the limit", async () => {
    const run = await test().runPipelineSource(
      returning(() => ({ records: [], cursor: { since: "x".repeat(100) }, hasMore: true })),
      { resource: "items", limits: { cursorBytes: 64 } }
    );
    expect(run.failure?.message).toContain(
      "cursor_too_large: resource `items` returned a 112 byte cursor; the limit is 64 bytes (limits.cursorBytes)"
    );
  });

  it("refuses a page with no hasMore or no records array", async () => {
    for (const page of [{ records: [] }, { records: {}, hasMore: false }, null]) {
      const run = await test().runPipelineSource(
        returning(() => page),
        { resource: "items" }
      );
      expect(run.failure?.code).toBe("source_page_invalid");
      expect(run.failure?.body).toMatchObject({ error: { code: "source_page_invalid" } });
    }
  });

  it("lets a thrown error through to be retried, and a PipelineSourceError refuse", async () => {
    const flaky = await test().runPipelineSource(
      returning(() => {
        throw new Error("upstream 503");
      }),
      { resource: "items" }
    );
    expect(flaky.failure).toMatchObject({
      code: "source_failed",
      retryable: true,
      message: "upstream 503"
    });

    const refused = await test().runPipelineSource(
      returning(() => {
        throw new PipelineSourceError("the cursor's API version is gone", "cursor_stale");
      }),
      { resource: "items" }
    );
    expect(refused.failure).toMatchObject({ code: "source_page_invalid", retryable: false });
    expect(refused.failure?.message).toContain(
      "cursor_stale: resource `items`: the cursor's API version is gone"
    );
  });

  it("takes a bare ctx as well as a test context", async () => {
    const run = await runPipelineSource(issues, test().ctx, { resource: "issues", maxPages: 2 });
    expect(run.pages).toHaveLength(2);
  });
});

describe("utf8Length and checkPipelinePage", () => {
  it("counts UTF-8 bytes without TextEncoder", () => {
    for (const s of ["", "abc", "é", "€", "😀", "a\u0000b", "\ud800x"]) {
      expect(utf8Length(s)).toBe(Buffer.byteLength(s, "utf8"));
    }
  });

  it("measures an empty page as [] and a null cursor as null", () => {
    expect(
      checkPipelinePage(
        "r",
        { records: [], hasMore: false },
        { recordsPerPage: 1, pageBytes: 2, cursorBytes: 4 }
      )
    ).toBeNull();
    expect(
      checkPipelinePage(
        "r",
        { records: [], hasMore: false },
        { recordsPerPage: 1, pageBytes: 1, cursorBytes: 4 }
      )?.code
    ).toBe("page_too_large");
  });
});
