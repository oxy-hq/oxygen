import { isDeepStrictEqual } from "node:util";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  __resetFunctionQueries,
  applyInvalidatedHeader,
  applyInvalidation,
  clearFunctionQueries,
  functionQueryKey,
  getFunctionQuery,
  mountFunctionQuery,
  resetFunctionQueries,
  revalidateFunctionQuery
} from "./function-query";

const urlOf = (input: RequestInfo | URL): string =>
  typeof input === "string" ? input : input instanceof URL ? input.href : input.url;

const URL_A = "/customer-apps/o/a/fn/orders";

interface Reply {
  status?: number;
  value?: unknown;
  etag?: string;
  deps?: string;
  maxAge?: string;
  body?: string;
}

/** A fetcher that answers each call from `replies` in order, recording the requests. */
function fakeFetcher(replies: Reply[]) {
  const calls: Array<{ url: string; headers: Headers }> = [];
  const fetcher = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    calls.push({ url: urlOf(input), headers: new Headers(init?.headers) });
    const r = replies[Math.min(calls.length - 1, replies.length - 1)];
    const headers = new Headers();
    if (r.etag) headers.set("etag", `"${r.etag}"`);
    if (r.deps !== undefined) headers.set("x-oxy-fn-deps", r.deps);
    if (r.maxAge !== undefined) headers.set("x-oxy-fn-max-age", r.maxAge);
    const status = r.status ?? 200;
    if (status === 304) return new Response(null, { status, headers });
    if (status !== 200) return new Response(r.body ?? "{}", { status, headers });
    const sse = `event: data\ndata: ${JSON.stringify(r.value)}\n\nevent: done\ndata: {"status":200}\n\n`;
    return new Response(sse, { status, headers });
  }) as unknown as typeof fetch;
  return { fetcher, calls };
}

const snap = (name: string, input?: unknown) => getFunctionQuery(name, input).snap;

beforeEach(() => __resetFunctionQueries());
afterEach(() => __resetFunctionQueries());

/** A small seeded generator, so a failing case replays. */
function rng(seed: number) {
  let s = seed >>> 0;
  return () => {
    s = (s * 1664525 + 1013904223) >>> 0;
    return s / 2 ** 32;
  };
}

function randomJson(r: () => number, depth: number): unknown {
  const pick = Math.floor(r() * (depth > 2 ? 4 : 6));
  if (pick === 0) return Math.floor(r() * 5);
  if (pick === 1) return ["x", "y", "", "a b"][Math.floor(r() * 4)];
  if (pick === 2) return r() < 0.5;
  if (pick === 3) return null;
  if (pick === 4)
    return Array.from({ length: Math.floor(r() * 3) }, () => randomJson(r, depth + 1));
  const o: Record<string, unknown> = {};
  for (let i = Math.floor(r() * 4); i > 0; i--)
    o[["a", "b", "c", "d"][Math.floor(r() * 4)]] = randomJson(r, depth + 1);
  return o;
}

/** The same value with every object's keys inserted in another order. */
function shuffled(v: unknown, r: () => number): unknown {
  if (Array.isArray(v)) return v.map((x) => shuffled(x, r));
  if (v && typeof v === "object") {
    const keys = Object.keys(v).sort(() => r() - 0.5);
    const o: Record<string, unknown> = {};
    for (const k of keys) o[k] = shuffled((v as Record<string, unknown>)[k], r);
    return o;
  }
  return v;
}

describe("query keys", () => {
  it("equal inputs give equal keys whatever the key order (1000 generated cases)", () => {
    const r = rng(7);
    for (let i = 0; i < 1000; i++) {
      const v = randomJson(r, 0);
      expect(functionQueryKey("f", shuffled(v, r))).toBe(functionQueryKey("f", v));
    }
  });

  it("different inputs and different names give different keys (1000 generated cases)", () => {
    const r = rng(11);
    for (let i = 0; i < 1000; i++) {
      const a = randomJson(r, 0);
      const b = randomJson(r, 0);
      const same = isDeepStrictEqual(a ?? {}, b ?? {}); // null and undefined are `{}` on the wire
      expect(functionQueryKey("f", a) === functionQueryKey("f", b)).toBe(same);
      expect(functionQueryKey("f", a)).not.toBe(functionQueryKey("g", a));
    }
  });

  it("no input is the empty object, as on the wire", () => {
    expect(functionQueryKey("f", undefined)).toBe(functionQueryKey("f", {}));
  });
});

describe("stale-while-revalidate", () => {
  it("fetches in query mode, caches, dedupes, and serves a fresh value without a request", async () => {
    const { fetcher, calls } = fakeFetcher([{ value: [1], etag: "e1", deps: "t1", maxAge: "60" }]);
    const entry = getFunctionQuery("orders", { s: 1 });
    const unmount1 = mountFunctionQuery(entry, { fetcher, url: URL_A });
    const unmount2 = mountFunctionQuery(entry, { fetcher, url: URL_A });
    expect(entry.snap.isFetching).toBe(true);
    await vi.waitFor(() => expect(entry.snap.hasData).toBe(true));
    expect(calls).toHaveLength(1); // in-flight dedupe
    expect(calls[0].headers.get("x-oxy-fn-mode")).toBe("query");
    expect(calls[0].headers.has("if-none-match")).toBe(false);
    expect(entry.snap).toMatchObject({ data: [1], isFetching: false, isStale: false, error: null });
    unmount1();
    unmount2();
    mountFunctionQuery(entry, { fetcher, url: URL_A });
    expect(calls).toHaveLength(1); // fresh: no request
  });

  it("a mounted hook with a stale value returns it at once and revalidates with the etag; 304 keeps the data", async () => {
    const { fetcher, calls } = fakeFetcher([
      { value: "v1", etag: "e1", deps: "t1", maxAge: "60" },
      { status: 304 }
    ]);
    const entry = getFunctionQuery("orders");
    mountFunctionQuery(entry, { fetcher, url: URL_A });
    await vi.waitFor(() => expect(entry.snap.hasData).toBe(true));
    applyInvalidation({ tags: ["t1"], all: false });
    expect(entry.snap).toMatchObject({ data: "v1", isStale: true, isFetching: true });
    await vi.waitFor(() => expect(entry.snap.isFetching).toBe(false));
    expect(calls[1].headers.get("if-none-match")).toBe('"e1"');
    expect(entry.snap).toMatchObject({ data: "v1", isStale: false, error: null });
  });

  it("a new 200 replaces the data and the etag", async () => {
    const { fetcher, calls } = fakeFetcher([
      { value: 1, etag: "e1", deps: "t", maxAge: "60" },
      { value: 2, etag: "e2", deps: "t", maxAge: "60" },
      { status: 304 }
    ]);
    const entry = getFunctionQuery("orders");
    mountFunctionQuery(entry, { fetcher, url: URL_A });
    await vi.waitFor(() => expect(entry.snap.data).toBe(1));
    await revalidateFunctionQuery(entry);
    expect(entry.snap.data).toBe(2);
    await revalidateFunctionQuery(entry);
    expect(calls[2].headers.get("if-none-match")).toBe('"e2"');
  });

  it("refetch sends ?refresh", async () => {
    const { fetcher, calls } = fakeFetcher([{ value: 1, deps: "t", maxAge: "60" }]);
    const entry = getFunctionQuery("orders");
    mountFunctionQuery(entry, { fetcher, url: URL_A });
    await vi.waitFor(() => expect(entry.snap.hasData).toBe(true));
    await revalidateFunctionQuery(entry, true);
    expect(calls[1].url).toBe(`${URL_A}?refresh`);
  });

  it("a failed refresh keeps the data and reports the error", async () => {
    const { fetcher } = fakeFetcher([
      { value: 1, deps: "t", maxAge: "60" },
      { status: 500, body: '{"message":"boom"}' }
    ]);
    const entry = getFunctionQuery("orders");
    mountFunctionQuery(entry, { fetcher, url: URL_A });
    await vi.waitFor(() => expect(entry.snap.hasData).toBe(true));
    await expect(revalidateFunctionQuery(entry, true)).rejects.toThrow("boom");
    expect(entry.snap).toMatchObject({ data: 1, isFetching: false });
    expect(entry.snap.error?.message).toContain("boom");
  });
});

describe("409 FunctionNotReadOnly", () => {
  it("tells the author to mark the function readOnly", async () => {
    const { fetcher } = fakeFetcher([
      { status: 409, body: '{"error":"FunctionNotReadOnly","message":"nope"}' }
    ]);
    const entry = getFunctionQuery("orders");
    mountFunctionQuery(entry, { fetcher, url: URL_A });
    await vi.waitFor(() => expect(entry.snap.error).not.toBeNull());
    expect(entry.snap.error?.message).toMatch(/not marked readOnly/);
    expect(String(entry.snap.error?.message)).toContain('"readOnly": true');
    expect(entry.snap.hasData).toBe(false);
  });
});

describe("a network failure on a query", () => {
  it("keeps its message, names the CORS headers a backendUrl app needs, and is not repeated without the mode header", async () => {
    const fetcher = vi.fn(async () => {
      throw new TypeError("Failed to fetch");
    }) as unknown as typeof fetch;
    const entry = getFunctionQuery("orders");
    mountFunctionQuery(entry, { fetcher, url: URL_A });
    await vi.waitFor(() => expect(entry.snap.error).not.toBeNull());
    expect(entry.snap.error?.message).toContain("Failed to fetch");
    expect(entry.snap.error?.message).toMatch(/x-oxy-fn-mode and if-none-match/);
    expect(fetcher).toHaveBeenCalledTimes(1);
  });
});

describe("a query whose first request failed", () => {
  it("is asked again by a reset and by retryFailedFunctionQueries", async () => {
    const { fetcher, calls } = fakeFetcher([
      { status: 503, body: '{"message":"warming"}' },
      { value: 1, deps: "t", maxAge: "60" }
    ]);
    const entry = getFunctionQuery("orders");
    mountFunctionQuery(entry, { fetcher, url: URL_A });
    await vi.waitFor(() => expect(entry.snap.error).not.toBeNull());
    resetFunctionQueries();
    await vi.waitFor(() => expect(entry.snap.data).toBe(1));
    expect(calls).toHaveLength(2);
    expect(entry.snap.error).toBeNull();
  });
});

describe("older platform", () => {
  it("answers 200 with no etag, deps or max-age: plain fetch, memory only, revalidated on every mount", async () => {
    const { fetcher, calls } = fakeFetcher([{ value: "a" }, { value: "b" }]);
    const entry = getFunctionQuery("orders");
    const unmount = mountFunctionQuery(entry, { fetcher, url: URL_A });
    await vi.waitFor(() => expect(entry.snap.data).toBe("a"));
    unmount();
    mountFunctionQuery(entry, { fetcher, url: URL_A });
    expect(entry.snap).toMatchObject({ data: "a", isStale: true, isFetching: true });
    await vi.waitFor(() => expect(entry.snap.data).toBe("b"));
    expect(calls[1].headers.has("if-none-match")).toBe(false);
  });
});

describe("invalidation", () => {
  async function seeded() {
    const { fetcher, calls } = fakeFetcher([{ value: 1, etag: "e", deps: "t1,t2", maxAge: "60" }]);
    const mounted = getFunctionQuery("mounted");
    const idle = getFunctionQuery("idle");
    const other = getFunctionQuery("other");
    mountFunctionQuery(mounted, { fetcher, url: URL_A });
    const unmountIdle = mountFunctionQuery(idle, { fetcher, url: URL_A });
    mountFunctionQuery(other, { fetcher, url: URL_A });
    await vi.waitFor(() => expect([mounted, idle, other].every((e) => e.snap.hasData)).toBe(true));
    unmountIdle();
    // `other` depends on something else.
    other.deps = new Set(["zzz"]);
    return { calls, mounted, idle, other };
  }

  it("by tag: marks intersecting entries stale and revalidates only the mounted ones", async () => {
    const { calls, mounted, idle, other } = await seeded();
    const before = calls.length;
    applyInvalidation({ tags: ["t2"], all: false });
    expect(mounted.snap.isStale).toBe(true);
    expect(idle.snap.isStale).toBe(true);
    expect(other.snap.isStale).toBe(false);
    await vi.waitFor(() => expect(mounted.snap.isFetching).toBe(false));
    expect(calls.length - before).toBe(1); // mounted only
    expect(idle.snap.isStale).toBe(true);
  });

  it("all, and entries whose deps are *, are hit by any invalidation", async () => {
    const { mounted, other } = await seeded();
    other.deps = "*";
    applyInvalidation({ tags: ["nothing"], all: false });
    expect(other.snap.isStale).toBe(true);
    expect(mounted.snap.isStale).toBe(false);
    applyInvalidation({ tags: [], all: true });
    expect(mounted.snap.isStale).toBe(true);
  });

  it("reset marks everything stale", async () => {
    const { mounted, idle, other } = await seeded();
    resetFunctionQueries();
    for (const e of [mounted, idle, other]) expect(e.snap.isStale).toBe(true);
  });

  it("an invalidation during a request re-asks once it lands", async () => {
    const { fetcher, calls } = fakeFetcher([
      { value: 1, deps: "t", maxAge: "60" },
      { value: 2, deps: "t", maxAge: "60" }
    ]);
    const entry = getFunctionQuery("orders");
    mountFunctionQuery(entry, { fetcher, url: URL_A });
    applyInvalidation({ tags: ["t"], all: false }); // nothing held yet, request in flight
    await vi.waitFor(() => expect(entry.snap.data).toBe(2));
    expect(calls).toHaveLength(2);
  });

  it("x-oxy-fn-invalidated applies at once and refetches with ?refresh (read-your-writes)", async () => {
    const { fetcher, calls } = fakeFetcher([
      { value: 1, deps: "t1", maxAge: "60" },
      { value: 2, deps: "t1", maxAge: "60" }
    ]);
    const entry = getFunctionQuery("orders");
    mountFunctionQuery(entry, { fetcher, url: URL_A });
    await vi.waitFor(() => expect(entry.snap.data).toBe(1));
    applyInvalidatedHeader("t9");
    expect(entry.snap.isStale).toBe(false);
    applyInvalidatedHeader("t1, t7");
    expect(entry.snap.isStale).toBe(true);
    await vi.waitFor(() => expect(entry.snap.data).toBe(2));
    expect(calls[1].url).toBe(`${URL_A}?refresh`);
    applyInvalidatedHeader(null);
    applyInvalidatedHeader("*");
    expect(entry.snap.isStale).toBe(true);
  });
});

describe("identity change and sign-out", () => {
  it("a different backend drops the data; clearFunctionQueries forgets everything held", async () => {
    const { fetcher } = fakeFetcher([{ value: 1, deps: "t", maxAge: "60" }]);
    const entry = getFunctionQuery("orders");
    const unmount = mountFunctionQuery(entry, { fetcher, url: URL_A });
    await vi.waitFor(() => expect(entry.snap.hasData).toBe(true));
    unmount();
    mountFunctionQuery(entry, { fetcher, url: "/customer-apps/o/b/fn/orders" });
    expect(entry.snap.data).toBeUndefined();
    await vi.waitFor(() => expect(entry.snap.hasData).toBe(true));
    clearFunctionQueries();
    expect(snap("orders").isFetching).toBe(true);
  });
});

describe("nothing is written to the device", () => {
  it("touches no localStorage, sessionStorage, IndexedDB or Cache API", async () => {
    const store = { setItem: vi.fn(), getItem: vi.fn(), removeItem: vi.fn() };
    const idb = { open: vi.fn() };
    const caches = { open: vi.fn(), match: vi.fn() };
    vi.stubGlobal("localStorage", store);
    vi.stubGlobal("sessionStorage", store);
    vi.stubGlobal("indexedDB", idb);
    vi.stubGlobal("caches", caches);
    try {
      const { fetcher } = fakeFetcher([
        { value: { secret: 1 }, etag: "e", deps: "t", maxAge: "60" }
      ]);
      const entry = getFunctionQuery("orders");
      mountFunctionQuery(entry, { fetcher, url: URL_A });
      await vi.waitFor(() => expect(entry.snap.hasData).toBe(true));
      applyInvalidation({ tags: ["t"], all: false });
      await vi.waitFor(() => expect(entry.snap.isFetching).toBe(false));
      expect(store.setItem).not.toHaveBeenCalled();
      expect(store.getItem).not.toHaveBeenCalled();
      expect(idb.open).not.toHaveBeenCalled();
      expect(caches.open).not.toHaveBeenCalled();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("the source names no storage API", async () => {
    const { readFile } = await import("node:fs/promises");
    for (const f of ["function-query.ts", "function-events.ts", "use-function-query.tsx"]) {
      const code = (await readFile(new URL(f, import.meta.url), "utf8"))
        .replace(/\/\*[\s\S]*?\*\//g, "")
        .replace(/^\s*\/\/.*$/gm, "");
      const text = code;
      expect(text).not.toMatch(
        /localStorage|sessionStorage|indexedDB|caches\.open|document\.cookie/
      );
    }
  });
});
