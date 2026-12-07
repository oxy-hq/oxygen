// @vitest-environment jsdom

/**
 * Execution tests for the boot kick (`boot.js`, injected ahead of `runtime.js`
 * by `crates/api-custom-apps-serve/src/client.rs`): it replays the queries the
 * SDK recorded on a previous load as ONE request and exposes the answers as
 * `window.__OXY_BOOT__`. Same approach as `customAppClientScripts.test.ts`:
 * the script is read off disk and evaluated against jsdom.
 */

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const SCRIPT = readFileSync(
  join(__dirname, "../../../crates/api-custom-apps-serve/src/client/boot.js"),
  "utf8"
);
const PROJECT = "11111111-1111-1111-1111-111111111111";
const APP = "22222222-2222-2222-2222-222222222222";
const KEY = `oxy-boot:${PROJECT}:${location.pathname}`;

type Entry = { id: string; kind: "query" | "semantic"; body: unknown };
const entry = (id: string): Entry => ({ id, kind: "query", body: { sql: `select '${id}'` } });
const record = (queries: Entry[]) => localStorage.setItem(KEY, JSON.stringify({ v: 1, queries }));

/** A response whose body the test feeds chunk by chunk. */
function streamingResponse(status = 200) {
  const enc = new TextEncoder();
  const queue: Array<{ done: boolean; value?: Uint8Array }> = [];
  let waiting: ((r: { done: boolean; value?: Uint8Array }) => void) | null = null;
  const push = (r: { done: boolean; value?: Uint8Array }) => {
    if (waiting) {
      const w = waiting;
      waiting = null;
      w(r);
    } else queue.push(r);
  };
  const resp = {
    status,
    ok: status === 200,
    body: {
      getReader: () => ({
        read: () =>
          queue.length
            ? Promise.resolve(queue.shift() as { done: boolean; value?: Uint8Array })
            : new Promise((resolve) => {
                waiting = resolve;
              })
      })
    }
  };
  return {
    resp,
    line: (obj: unknown) => push({ done: false, value: enc.encode(`${JSON.stringify(obj)}\n`) }),
    chunk: (text: string) => push({ done: false, value: enc.encode(text) }),
    end: () => push({ done: true })
  };
}

function boot(fetchImpl: (url: string, init: RequestInit) => Promise<unknown>) {
  const fetchSpy = vi.fn(fetchImpl);
  vi.stubGlobal("fetch", fetchSpy);
  (window as unknown as Record<string, unknown>).__OXY_APP__ = {
    basePath: "/customer-apps/acme/sales/",
    projectId: PROJECT,
    appId: APP
  };
  // eslint-disable-next-line @typescript-eslint/no-implied-eval
  new Function(SCRIPT)();
  return fetchSpy;
}

const tick = () => new Promise((r) => setTimeout(r, 0));
const boots = () =>
  (
    window as unknown as {
      __OXY_BOOT__?: {
        v: number;
        get(id: string): Promise<{ status: number; body: unknown }> | undefined;
        done: Promise<void>;
      };
    }
  ).__OXY_BOOT__;

beforeEach(() => {
  localStorage.clear();
  delete (window as unknown as Record<string, unknown>).__OXY_BOOT__;
});
afterEach(() => {
  vi.unstubAllGlobals();
  Object.defineProperty(document, "prerendering", { configurable: true, value: undefined });
});

describe("boot.js", () => {
  it("sends no request and sets no global without a recorded set", () => {
    const f = boot(async () => streamingResponse().resp);
    expect(f).not.toHaveBeenCalled();
    expect(boots()).toBeUndefined();
  });

  it("ignores bad JSON, a wrong version, and an empty set", () => {
    for (const raw of [
      "{nope",
      JSON.stringify({ v: 2, queries: [entry("a")] }),
      '{"v":1,"queries":[]}'
    ]) {
      localStorage.setItem(KEY, raw);
      const f = boot(async () => streamingResponse().resp);
      expect(f).not.toHaveBeenCalled();
      expect(boots()).toBeUndefined();
    }
  });

  it("ignores a set of 13 and accepts a set of 12", () => {
    record(Array.from({ length: 13 }, (_, i) => entry(`q${i}`)));
    const f13 = boot(async () => streamingResponse().resp);
    expect(f13).not.toHaveBeenCalled();
    expect(boots()).toBeUndefined();
    record(Array.from({ length: 12 }, (_, i) => entry(`q${i}`)));
    const f12 = boot(async () => streamingResponse().resp);
    expect(f12).toHaveBeenCalledTimes(1);
  });

  it("sends the request the SDK fetcher would", () => {
    record([entry("a")]);
    const f = boot(async () => streamingResponse().resp);
    const [url, init] = f.mock.calls[0] as [string, RequestInit];
    expect(url).toBe(`/api/projects/${PROJECT}/boot`);
    expect(init.method).toBe("POST");
    expect(init.credentials).toBe("include");
    expect(init.headers).toMatchObject({ "content-type": "application/json", "x-oxy-app": APP });
    expect(JSON.parse(init.body as string)).toEqual({ v: 1, queries: [entry("a")] });
  });

  it("resolves each id as its line arrives, before the stream ends", async () => {
    record([entry("a"), entry("b"), entry("c")]);
    const s = streamingResponse();
    boot(async () => s.resp);
    const order: string[] = [];
    const b = boots();
    expect(b?.v).toBe(1);
    expect(b?.get("nope")).toBeUndefined();
    for (const id of ["a", "b", "c"]) {
      void b?.get(id)?.then(() => order.push(id));
    }
    let ended = false;
    void b?.done.then(() => {
      ended = true;
    });
    s.line({ id: "b", status: 200, body: { n: 2 } });
    await tick();
    expect(order).toEqual(["b"]);
    // A line split across chunks still parses.
    s.chunk('{"id":"c","status":404,');
    s.chunk('"body":null}\n');
    await tick();
    expect(order).toEqual(["b", "c"]);
    expect(ended).toBe(false);
    await expect(b?.get("b")).resolves.toEqual({ status: 200, body: { n: 2 } });
    await expect(b?.get("c")).resolves.toEqual({ status: 404, body: null });
    s.line({ id: "a", status: 200, body: 1 });
    s.end();
    await b?.done;
    expect(order).toEqual(["b", "c", "a"]);
  });

  it("rejects an id the stream never delivered, once it ends", async () => {
    record([entry("a"), entry("b")]);
    const s = streamingResponse();
    boot(async () => s.resp);
    const b = boots();
    s.line({ id: "a", status: 200, body: 1 });
    s.end();
    await b?.done;
    await expect(b?.get("a")).resolves.toEqual({ status: 200, body: 1 });
    await expect(b?.get("b")).rejects.toThrow();
  });

  it("rejects every id on a non-200 answer, and done still resolves", async () => {
    record([entry("a"), entry("b")]);
    boot(async () => streamingResponse(403).resp);
    const b = boots();
    await expect(b?.get("a")).rejects.toThrow();
    await expect(b?.get("b")).rejects.toThrow();
    await expect(b?.done).resolves.toBeUndefined();
  });

  it("rejects every id when fetch throws or rejects", async () => {
    record([entry("a")]);
    boot(() => {
      throw new Error("boom");
    });
    await expect(boots()?.get("a")).rejects.toThrow();
    await expect(boots()?.done).resolves.toBeUndefined();
    delete (window as unknown as Record<string, unknown>).__OXY_BOOT__;
    boot(() => Promise.reject(new Error("offline")));
    await expect(boots()?.get("a")).rejects.toThrow();
  });

  it("rejects when the response has no readable stream", async () => {
    record([entry("a")]);
    boot(async () => ({ status: 200, ok: true, body: null }));
    await expect(boots()?.get("a")).rejects.toThrow();
  });

  it("survives storage that throws", () => {
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("denied");
    });
    const f = boot(async () => streamingResponse().resp);
    expect(f).not.toHaveBeenCalled();
    expect(boots()).toBeUndefined();
    vi.restoreAllMocks();
  });

  it("does not kick while prerendering, and never registers a late kick", () => {
    record([entry("a")]);
    Object.defineProperty(document, "prerendering", { configurable: true, value: true });
    const f = boot(async () => streamingResponse().resp);
    document.dispatchEvent(new Event("prerenderingchange"));
    expect(f).not.toHaveBeenCalled();
    expect(boots()).toBeUndefined();
  });
});
