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
    expect(over.failure).toMatchObject({ code: "source_refused_page", retryable: false });
    expect(over.failure?.message).toContain("the limit is 25000 (limits.recordsPerPage)");
    expect(enforcedPipelineLimits(undefined)).toEqual(CEILING_PIPELINE_PAGE_LIMITS);
    expect(enforcedPipelineLimits({ pageBytes: 10 })).toEqual({
      ...CEILING_PIPELINE_PAGE_LIMITS,
      pageBytes: 10
    });
  });

  it("counts the deadline from the timeout the host sends, less a margin", async () => {
    const seen: PipelinePageInput[] = [];
    const handler = returning(() => ({ records: [], hasMore: false }), seen);
    const before = Date.now();
    // No timeoutSeconds option: the host's, 300 s by default, less 30 s.
    const run = await test().runPipelineSource(handler, { resource: "items" });
    const after = Date.now();
    expect(run.pages[0].request).toMatchObject({ resource: "items", timeoutSeconds: 300 });
    expect(seen[0].deadline).toBeGreaterThanOrEqual(before + 270_000);
    expect(seen[0].deadline).toBeLessThanOrEqual(after + 270_000);
    expect(seen[0].timeLeft()).toBeLessThanOrEqual(270_000);
    expect(seen[0].timeLeft()).toBeGreaterThan(260_000);
    // A manifest timeoutSeconds of 60 reaches the source in the request: 60 s less 6 s.
    await test().runPipelineSource(handler, { resource: "items", timeoutSeconds: 60 });
    expect(seen[1].timeLeft()).toBeLessThanOrEqual(54_000);
    expect(seen[1].timeLeft()).toBeGreaterThan(53_000);
    // A host that sends none (before #5594): 300 s, what a current host gives.
    await test().runPipelineSource(handler, { resource: "items", timeoutSeconds: null });
    expect(seen[2].timeLeft()).toBeLessThanOrEqual(270_000);
    expect(seen[2].timeLeft()).toBeGreaterThan(260_000);
  });

  it("t.runPipelineSource sends the manifest function's timeoutSeconds, as the host does", async () => {
    const seen: PipelinePageInput[] = [];
    const handler = returning(() => ({ records: [], hasMore: false }), seen);
    const t = createTestContext(
      { ...manifest, functions: { "pull-acme": { pipelineSource: true, timeoutSeconds: 60 } } },
      { function: "pull-acme" }
    );
    const run = await t.runPipelineSource(handler, { resource: "items" });
    expect(run.pages[0].request.timeoutSeconds).toBe(60);
    expect(seen[0].timeLeft()).toBeLessThanOrEqual(54_000);
    const none = createTestContext(
      { ...manifest, functions: { "pull-acme": { pipelineSource: true } } },
      { function: "pull-acme" }
    );
    const defaulted = await none.runPipelineSource(handler, { resource: "items" });
    expect(defaulted.pages[0].request.timeoutSeconds).toBe(300);
  });

  it("stops at the shorter of an explicit timeoutSeconds and the host's", async () => {
    const seen: PipelinePageInput[] = [];
    const page = () => ({ records: [], hasMore: false });
    const explicit = (timeoutSeconds: number) =>
      definePipelineSource({
        timeoutSeconds,
        resources: {
          items: (_c, input) => {
            seen.push(input);
            return page();
          }
        }
      });
    await test().runPipelineSource(explicit(20), { resource: "items" });
    expect(seen[0].timeLeft()).toBeLessThanOrEqual(18_000);
    expect(seen[0].timeLeft()).toBeGreaterThan(17_000);
    await test().runPipelineSource(explicit(300), { resource: "items", timeoutSeconds: 60 });
    expect(seen[1].timeLeft()).toBeLessThanOrEqual(54_000);
    expect(seen[1].timeLeft()).toBeGreaterThan(53_000);
  });

  it("throws when an explicit timeoutSeconds is not a whole number from 1 to 300", () => {
    for (const bad of [0, -1, 301, 1.5, Number.NaN, "60"]) {
      expect(() => definePipelineSource({ timeoutSeconds: bad as number, resources: {} })).toThrow(
        "`timeoutSeconds` must be an integer in [1, 300]"
      );
    }
    expect(() => definePipelineSource({ timeoutSeconds: 1, resources: {} })).not.toThrow();
    expect(() => definePipelineSource({ timeoutSeconds: 300, resources: {} })).not.toThrow();
  });

  it("refuses a resource it has no handler for, without a retry, naming the declared ones", async () => {
    const run = await test().runPipelineSource(issues, { resource: "comments" });
    expect(run.pages).toEqual([]);
    expect(run.failure).toMatchObject({
      code: "source_refused_page",
      retryable: false,
      status: 200,
      message:
        "resource_unknown: resource `comments` has no handler in definePipelineSource; it declares `issues`"
    });
    expect(run.failure?.body).toEqual({
      error: {
        code: "resource_unknown",
        message: "resource `comments` has no handler in definePipelineSource; it declares `issues`"
      }
    });
  });

  it("refuses with nothing but { error: { code, message } }, the body the host reads as a refusal", async () => {
    const res = await issues(
      { method: "POST", headers: {}, body: JSON.stringify({ resource: "nope", cursor: null }) },
      test().ctx
    );
    expect(res.status).toBe(200);
    expect(await res.text()).toBe(
      '{"error":{"code":"resource_unknown","message":"resource `nope` has no handler in definePipelineSource; it declares `issues`"}}'
    );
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
      expect(run.failure?.code).toBe("source_refused_page");
      expect(run.failure?.message).toContain("record_not_object: resource `items`: record 1 is");
    }
  });

  it("refuses a record JSON cannot hold, rather than throwing into a retry", async () => {
    const run = await test().runPipelineSource(
      returning(() => ({ records: [{ n: 1n }], hasMore: false })),
      { resource: "items" }
    );
    expect(run.failure).toMatchObject({ code: "source_refused_page", retryable: false });
    expect(run.failure?.message).toContain(
      "record_not_object: resource `items`: record 0 is not JSON"
    );
  });

  it("sends a long refusal whole, and the host keeps 300 characters of it", async () => {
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
    const { error } = await res.json();
    expect(error.message).toContain("`resource_39`");
    const run = await test().runPipelineSource(many, { resource: "nope" });
    expect(run.failure?.code).toBe("source_refused_page");
    expect(run.failure?.message).toHaveLength(300);
    expect(run.failure?.message.startsWith("resource_unknown: resource `nope`")).toBe(true);
  });

  it("reads an answer's error as the host does: it wins over a page, null is none, a bad one is invalid", async () => {
    const answering = (body: unknown) => async () => Response.json(body);
    const run = (body: unknown) => test().runPipelineSource(answering(body), { resource: "items" });
    const beside = await run({
      records: [{ id: 1 }],
      cursor: { at: 1 },
      hasMore: true,
      error: { code: "partial", message: "upstream cut the page short" }
    });
    expect(beside.pages).toEqual([]);
    expect(beside.failure).toMatchObject({
      code: "source_refused_page",
      retryable: false,
      message: "partial: upstream cut the page short"
    });
    expect((await run({ records: [], hasMore: false, error: null })).failure).toBeUndefined();
    for (const bad of [
      { error: "nope" },
      { error: { code: "x" } },
      { error: { code: "  ", message: "m" } },
      { records: [], hasMore: false, error: { code: "x", message: 1 } }
    ]) {
      expect((await run(bad)).failure).toMatchObject({
        code: "source_page_invalid",
        retryable: false
      });
    }
    const marked = await run({
      error: { code: "bad code/x", message: "line one\nline two [pipeline:retry] end" }
    });
    expect(marked.failure?.message).toBe("bad_code_x: line one line two  end");
  });

  it("refuses with source_refused when a PipelineSourceError's code is empty", async () => {
    const run = await test().runPipelineSource(
      returning(() => {
        throw new PipelineSourceError("gone", " ");
      }),
      { resource: "items" }
    );
    expect(run.failure).toMatchObject({
      code: "source_refused_page",
      message: "source_refused: resource `items`: gone"
    });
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
      expect(run.failure?.code).toBe("source_refused_page");
      expect(run.failure?.message).toMatch(/^source_page_invalid: resource `items`: /);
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
    expect(refused.failure).toMatchObject({ code: "source_refused_page", retryable: false });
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
