// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  __resetFunctionEvents,
  functionEventsState,
  retainFunctionEvents
} from "./function-events";
import { __resetFunctionQueries, getFunctionQuery, mountFunctionQuery } from "./function-query";

const urlOf = (input: RequestInfo | URL): string =>
  typeof input === "string" ? input : input instanceof URL ? input.href : input.url;

const URL_A = "/customer-apps/o/a/fn/orders";
const EVENTS = "/customer-apps/o/a/__oxy/fn-events";

class FakeSource {
  static all: FakeSource[] = [];
  listeners = new Map<string, Array<(e: unknown) => void>>();
  onerror: (() => void) | null = null;
  closed = false;
  constructor(
    public url: string,
    public init?: { withCredentials?: boolean }
  ) {
    FakeSource.all.push(this);
  }
  addEventListener(type: string, fn: (e: unknown) => void) {
    this.listeners.set(type, [...(this.listeners.get(type) ?? []), fn]);
  }
  close() {
    this.closed = true;
  }
  emit(type: string, data?: unknown) {
    for (const fn of this.listeners.get(type) ?? []) fn({ data });
  }
}

function sse(value: unknown, deps = "t1") {
  return new Response(
    `event: data\ndata: ${JSON.stringify(value)}\n\nevent: done\ndata: {"status":200}\n\n`,
    {
      headers: { etag: '"e"', "x-oxy-fn-deps": deps, "x-oxy-fn-max-age": "60" }
    }
  );
}

beforeEach(() => {
  vi.useFakeTimers();
  FakeSource.all = [];
  vi.stubGlobal("EventSource", FakeSource);
});
afterEach(() => {
  __resetFunctionEvents();
  __resetFunctionQueries();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe("one shared stream", () => {
  it("opens when the first user mounts, is shared, and closes when the last leaves", () => {
    const r1 = retainFunctionEvents(EVENTS);
    const r2 = retainFunctionEvents(EVENTS);
    expect(FakeSource.all).toHaveLength(1);
    expect(FakeSource.all[0].url).toBe(EVENTS);
    expect(FakeSource.all[0].init?.withCredentials).toBe(true);
    r1();
    r1(); // releasing twice does not release the other user
    vi.advanceTimersByTime(1);
    expect(FakeSource.all[0].closed).toBe(false);
    r2();
    expect(FakeSource.all[0].closed).toBe(false); // a short grace first
    vi.advanceTimersByTime(1);
    expect(FakeSource.all[0].closed).toBe(true);
    expect(functionEventsState()).toBe("idle");
  });

  it("an effect that releases and retains at once keeps the stream", () => {
    const r1 = retainFunctionEvents(EVENTS);
    r1();
    const r2 = retainFunctionEvents(EVENTS);
    vi.advanceTimersByTime(1);
    expect(FakeSource.all).toHaveLength(1);
    expect(FakeSource.all[0].closed).toBe(false);
    r2();
  });

  it("a stream reopened after a close resets what was held meanwhile", async () => {
    const fetcher = vi.fn(async () => sse(1)) as unknown as typeof fetch;
    const entry = getFunctionQuery("orders");
    mountFunctionQuery(entry, { fetcher, url: URL_A });
    await vi.advanceTimersByTimeAsync(0);
    expect(entry.snap.isStale).toBe(false);
    retainFunctionEvents(EVENTS)();
    vi.advanceTimersByTime(1); // closed: events may have been missed
    retainFunctionEvents(EVENTS);
    FakeSource.all[1].emit("open");
    expect(entry.snap.isStale).toBe(true);
  });

  it("invalidate events mark matching entries stale and revalidate the mounted ones; reset marks all", async () => {
    let n = 0;
    const fetcher = vi.fn(async () => sse(++n)) as unknown as typeof fetch;
    const entry = getFunctionQuery("orders");
    mountFunctionQuery(entry, { fetcher, url: URL_A });
    await vi.advanceTimersByTimeAsync(0);
    expect(entry.snap.data).toBe(1);
    retainFunctionEvents(EVENTS);
    const es = FakeSource.all[0];
    es.emit("open");
    expect(functionEventsState()).toBe("live");
    es.emit("invalidate", JSON.stringify({ tags: ["zzz"], all: false }));
    expect(entry.snap.isStale).toBe(false);
    es.emit("invalidate", JSON.stringify({ tags: ["t1"], all: false }));
    expect(entry.snap.isStale).toBe(true);
    await vi.waitFor(() => expect(entry.snap.data).toBe(2));
    es.emit("invalidate", JSON.stringify({ tags: [], all: true }));
    await vi.waitFor(() => expect(entry.snap.data).toBe(3));
    es.emit("reset");
    await vi.waitFor(() => expect(entry.snap.data).toBe(4));
  });
});

describe("older platform (events answer 404)", () => {
  it("disables events quietly; queries revalidate on window focus instead", async () => {
    let n = 0;
    const fetcher = vi.fn(async () => sse(++n)) as unknown as typeof fetch;
    vi.stubGlobal("fetch", async (input: RequestInfo | URL) => {
      expect(urlOf(input)).toBe(EVENTS);
      return new Response("", { status: 404 });
    });
    const entry = getFunctionQuery("orders");
    mountFunctionQuery(entry, { fetcher, url: URL_A });
    await vi.waitFor(() => expect(entry.snap.data).toBe(1));
    const release = retainFunctionEvents(EVENTS);
    FakeSource.all[0].onerror?.();
    await vi.waitFor(() => expect(functionEventsState()).toBe("disabled"));
    expect(FakeSource.all).toHaveLength(1); // no reconnect storm
    window.dispatchEvent(new Event("focus"));
    await vi.waitFor(() => expect(entry.snap.data).toBe(2));
    release();
  });
});

describe("a backend that answers the stream path with a page", () => {
  it("disables events: a 200 that is not an event stream is no stream", async () => {
    vi.stubGlobal(
      "fetch",
      async () => new Response("<html></html>", { headers: { "content-type": "text/html" } })
    );
    retainFunctionEvents(EVENTS);
    FakeSource.all[0].onerror?.();
    await vi.waitFor(() => expect(functionEventsState()).toBe("disabled"));
  });
});

describe("reconnect", () => {
  it("backs off, reconnects, and treats the gap as a reset", async () => {
    vi.useFakeTimers();
    const fetcher = vi.fn(async () => sse(1)) as unknown as typeof fetch;
    retainFunctionEvents(EVENTS);
    const first = FakeSource.all[0];
    first.emit("open");
    const entry = getFunctionQuery("orders");
    mountFunctionQuery(entry, { fetcher, url: URL_A });
    await vi.advanceTimersByTimeAsync(0);
    expect(entry.snap.hasData).toBe(true);
    first.onerror?.();
    expect(first.closed).toBe(true);
    await vi.advanceTimersByTimeAsync(1000);
    expect(FakeSource.all).toHaveLength(2);
    FakeSource.all[1].emit("open");
    expect(entry.snap.isFetching || entry.snap.isStale).toBe(true);
  });
});
