// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  __resetBootStore,
  BOOT_READY_MARK,
  BOOT_STALL_MS,
  BOOT_WAIT_MS,
  claimBoot,
  noteQuery,
  semanticQueryKey
} from "./boot-store";
import { __clearQueryCache, queryKey, sharedQuery } from "./query-cache";
import { loadSemanticRows } from "./semantic-load";

const ROWS = { columns: ["a"], rows: [[1]] };
const fetchOk = () => vi.fn(async () => new Response(JSON.stringify(ROWS), { status: 200 }));

function setBoot(get: (id: string) => Promise<{ status: number; body: unknown }> | undefined) {
  (globalThis as Record<string, unknown>).__OXY_BOOT__ = { v: 1, get, done: Promise.resolve() };
}

describe("boot store", () => {
  beforeEach(() => {
    __clearQueryCache();
    __resetBootStore();
    localStorage.clear();
  });
  afterEach(() => {
    delete (globalThis as Record<string, unknown>).__OXY_BOOT__;
    vi.useRealTimers();
  });

  it("a boot hit avoids the fetch and fills the cache", async () => {
    const id = queryKey("p", undefined, "select 1");
    setBoot((i) => (i === id ? Promise.resolve({ status: 200, body: ROWS }) : undefined));
    const f = fetchOk();
    expect(await sharedQuery(f, "p", "select 1", undefined)).toEqual(ROWS);
    expect(f).not.toHaveBeenCalled();
    expect(await sharedQuery(f, "p", "select 1", undefined)).toEqual(ROWS);
    expect(f).not.toHaveBeenCalled();
  });

  it("falls back to fetch on a non-2xx boot result", async () => {
    setBoot(() => Promise.resolve({ status: 500, body: { error: "x" } }));
    const f = fetchOk();
    expect(await sharedQuery(f, "p", "select 1", undefined)).toEqual(ROWS);
    expect(f).toHaveBeenCalledTimes(1);
  });

  it("falls back to fetch when the boot promise rejects", async () => {
    setBoot(() => Promise.reject(new Error("stream ended")));
    const f = fetchOk();
    expect(await sharedQuery(f, "p", "select 1", undefined)).toEqual(ROWS);
    expect(f).toHaveBeenCalledTimes(1);
  });

  it("falls back when boot does not know the id", async () => {
    setBoot(() => undefined);
    const f = fetchOk();
    await sharedQuery(f, "p", "select 1", undefined);
    expect(f).toHaveBeenCalledTimes(1);
  });

  it("behaves as before without __OXY_BOOT__", async () => {
    const f = fetchOk();
    expect(await sharedQuery(f, "p", "select 1", undefined)).toEqual(ROWS);
    expect(f).toHaveBeenCalledTimes(1);
  });

  it("a 2xx boot body that is not rows is an error, as a fetched one is", async () => {
    setBoot(() => Promise.resolve({ status: 200, body: {} }));
    await expect(sharedQuery(fetchOk(), "p", "select 1", undefined)).rejects.toMatchObject({
      code: "malformed_read"
    });
  });

  it("two hooks with one key share one boot result, which is consumed once", async () => {
    const get = vi.fn(() => Promise.resolve({ status: 200, body: ROWS }));
    setBoot(get);
    const f = fetchOk();
    const [a, b] = await Promise.all([
      sharedQuery(f, "p", "select 1", undefined),
      sharedQuery(f, "p", "select 1", undefined)
    ]);
    expect(a).toEqual(b);
    expect(get).toHaveBeenCalledTimes(1);
    expect(f).not.toHaveBeenCalled();
    // refetch bypasses boot
    await sharedQuery(f, "p", "select 1", undefined, { force: true });
    expect(f).toHaveBeenCalledTimes(1);
    expect(await claimBoot(queryKey("p", undefined, "select 1"))).toBeUndefined();
  });

  it("the semantic key is the project and the exact body", () => {
    const body = { v: 1, topic: "t", measures: ["m"] };
    expect(semanticQueryKey("p", body)).toBe(`semantic\u0000p\u0000${JSON.stringify(body)}`);
  });

  describe("recording", () => {
    const stored = (p = "p") => localStorage.getItem(`oxy-boot:${p}:${location.pathname}`);

    it("writes the first-window set once, at the end of the window", async () => {
      vi.useFakeTimers();
      const f = fetchOk();
      void sharedQuery(f, "p", "select 1", "wh", { params: { x: "1" } });
      noteQuery(
        "p",
        { id: semanticQueryKey("p", { v: 1 }), kind: "semantic", body: { v: 1 } },
        Promise.resolve()
      );
      await vi.advanceTimersByTimeAsync(2999);
      expect(stored()).toBeNull();
      await vi.advanceTimersByTimeAsync(2);
      const rec = JSON.parse(stored() as string);
      expect(rec.v).toBe(1);
      expect(rec.queries).toEqual([
        {
          id: queryKey("p", "wh", "select 1", { x: "1" }),
          kind: "query",
          body: { sql: "select 1", database: "wh", params: { x: "1" } }
        },
        { id: semanticQueryKey("p", { v: 1 }), kind: "semantic", body: { v: 1 } }
      ]);
      expect(stored()).not.toContain('"rows"');
    });

    it("ignores queries started after the window", async () => {
      vi.useFakeTimers();
      void sharedQuery(fetchOk(), "p", "select 1", undefined);
      await vi.advanceTimersByTimeAsync(3001);
      const before = stored();
      void sharedQuery(fetchOk(), "p", "select 2", undefined);
      await vi.advanceTimersByTimeAsync(5000);
      expect(stored()).toBe(before);
    });

    it("caps the set at 12 and drops duplicates", async () => {
      vi.useFakeTimers();
      const f = fetchOk();
      for (let i = 0; i < 20; i++) void sharedQuery(f, "p", `select ${i}`, undefined);
      void sharedQuery(f, "p", "select 0", undefined);
      await vi.advanceTimersByTimeAsync(3001);
      expect(JSON.parse(stored() as string).queries).toHaveLength(12);
    });

    it("survives storage that throws", async () => {
      vi.useFakeTimers();
      const spy = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
        throw new Error("denied");
      });
      void sharedQuery(fetchOk(), "p", "select 1", undefined);
      await expect(vi.advanceTimersByTimeAsync(3001)).resolves.not.toThrow();
      spy.mockRestore();
    });

    it("marks oxy-data-ready once the first-window queries settle", async () => {
      vi.useFakeTimers();
      const mark = vi.spyOn(performance, "mark");
      let release!: () => void;
      const slow = vi.fn(
        () =>
          new Promise<Response>((r) => {
            release = () => r(new Response(JSON.stringify(ROWS), { status: 200 }));
          })
      );
      void sharedQuery(slow, "p", "select 1", undefined);
      await vi.advanceTimersByTimeAsync(3001);
      expect(mark).not.toHaveBeenCalledWith(BOOT_READY_MARK);
      release();
      await vi.advanceTimersByTimeAsync(10);
      expect(mark).toHaveBeenCalledWith(BOOT_READY_MARK);
      mark.mockRestore();
    });
  });
});

describe("a boot answer that never comes", () => {
  beforeEach(() => {
    __clearQueryCache();
    __resetBootStore();
    vi.useFakeTimers();
  });
  afterEach(() => {
    delete (globalThis as Record<string, unknown>).__OXY_BOOT__;
    vi.useRealTimers();
  });

  it("SQL fetches after the wait, and refetch works", async () => {
    setBoot(() => new Promise(() => {}));
    const f = fetchOk();
    const p = sharedQuery(f, "p", "select 1", undefined);
    await vi.advanceTimersByTimeAsync(BOOT_WAIT_MS + 1);
    expect(await p).toEqual(ROWS);
    expect(f).toHaveBeenCalledTimes(1);
    await sharedQuery(f, "p", "select 1", undefined, { force: true });
    expect(f).toHaveBeenCalledTimes(2);
  });

  it("semantic fetches after the wait, and refetch works", async () => {
    setBoot(() => new Promise(() => {}));
    const f = fetchOk();
    const args = {
      fetcher: f,
      projectId: "p",
      input: { topic: "t" },
      debug: false,
      signal: new AbortController().signal
    };
    const p = loadSemanticRows({ ...args, useBoot: true });
    await vi.advanceTimersByTimeAsync(BOOT_WAIT_MS + 1);
    expect(await p).toMatchObject(ROWS);
    expect(f).toHaveBeenCalledTimes(1);
    await loadSemanticRows({ ...args, useBoot: false });
    expect(f).toHaveBeenCalledTimes(2);
  });

  it("fetches as soon as the boot request is done without the id", async () => {
    (globalThis as Record<string, unknown>).__OXY_BOOT__ = {
      v: 1,
      get: () => new Promise(() => {}),
      done: Promise.resolve()
    };
    const f = fetchOk();
    const p = sharedQuery(f, "p", "select 1", undefined);
    await vi.advanceTimersByTimeAsync(1);
    expect(await p).toEqual(ROWS);
    expect(f).toHaveBeenCalledTimes(1);
  });

  it("with `done` pending, an answer after 8 s is used with no fetch", async () => {
    let answer!: (r: { status: number; body: unknown }) => void;
    (globalThis as Record<string, unknown>).__OXY_BOOT__ = {
      v: 1,
      get: () => new Promise((r) => (answer = r)),
      done: new Promise(() => {})
    };
    const f = fetchOk();
    const p = sharedQuery(f, "p", "select 1", undefined);
    await vi.advanceTimersByTimeAsync(8000);
    answer({ status: 200, body: ROWS });
    expect(await p).toEqual(ROWS);
    expect(f).not.toHaveBeenCalled();
  });

  it("with `done` that never settles, falls back at BOOT_STALL_MS", async () => {
    (globalThis as Record<string, unknown>).__OXY_BOOT__ = {
      v: 1,
      get: () => new Promise(() => {}),
      done: new Promise(() => {})
    };
    const f = fetchOk();
    const p = sharedQuery(f, "p", "select 1", undefined);
    await vi.advanceTimersByTimeAsync(BOOT_STALL_MS - 1);
    expect(f).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(2);
    expect(await p).toEqual(ROWS);
    expect(f).toHaveBeenCalledTimes(1);
  });

  it("ignores a late answer", async () => {
    let late!: (r: { status: number; body: unknown }) => void;
    setBoot(() => new Promise((r) => (late = r)));
    const f = fetchOk();
    const p = sharedQuery(f, "p", "select 1", undefined);
    await vi.advanceTimersByTimeAsync(BOOT_WAIT_MS + 1);
    late({ status: 200, body: { columns: ["z"], rows: [] } });
    expect(await p).toEqual(ROWS);
  });
});
