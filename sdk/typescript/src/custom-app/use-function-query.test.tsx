// @vitest-environment jsdom
//
// `useFunctionQuery` mounted behind the real provider, so the read-your-writes
// header is read by the same fetcher wrapper an app gets.

import * as React from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { __resetFunctionEvents } from "./function-events";
import { __resetFunctionQueries } from "./function-query";
import { mount, type Page, servePage, settle } from "./notifications.harness";
import { useFunction } from "./react";
import { useFunctionQuery } from "./use-function-query";

const urlOf = (input: RequestInfo | URL): string =>
  typeof input === "string" ? input : input instanceof URL ? input.href : input.url;

let page: Page | null = null;
let seen: Array<{ data: unknown; isLoading: boolean; isStale: boolean; error: Error | null }> = [];
let writer: ReturnType<typeof useFunction> | null = null;
let refetch: (() => Promise<unknown>) | null = null;

function Probe({ enabled = true }: { enabled?: boolean }) {
  const q = useFunctionQuery<number>("orders", { b: 1, a: 2 }, { enabled });
  seen.push({ data: q.data, isLoading: q.isLoading, isStale: q.isStale, error: q.error });
  refetch = q.refetch;
  writer = useFunction("place-order");
  return <div id='out'>{String(q.data)}</div>;
}

function fnResponse(value: unknown, headers: Record<string, string> = {}): Response {
  return new Response(
    `event: data\ndata: ${JSON.stringify(value)}\n\nevent: done\ndata: {"status":200}\n\n`,
    { headers }
  );
}

beforeEach(() => {
  vi.useFakeTimers();
  seen = [];
  servePage();
  __resetFunctionQueries();
  __resetFunctionEvents();
});
afterEach(async () => {
  await page?.unmount();
  page = null;
  vi.useRealTimers();
});

describe("useFunctionQuery", () => {
  it("loads, shares the canonical key, and refetches after a write through useFunction", async () => {
    let n = 0;
    const urls: string[] = [];
    const fetcher = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = urlOf(input);
      urls.push(url);
      if (url.includes("/fn/place-order"))
        return fnResponse("ok", { "x-oxy-fn-invalidated": "t1" });
      expect(new Headers(init?.headers).get("x-oxy-fn-mode")).toBe("query");
      expect(JSON.parse(typeof init?.body === "string" ? init.body : "")).toEqual({ a: 2, b: 1 });
      return fnResponse(++n, { etag: '"e"', "x-oxy-fn-deps": "t1", "x-oxy-fn-max-age": "60" });
    }) as unknown as typeof fetch;
    page = await mount(<Probe />, fetcher);
    await settle(10);
    expect(page.container.querySelector("#out")?.textContent).toBe("1");
    expect(seen[0]).toMatchObject({ data: undefined, isLoading: true });
    await React.act(async () => {
      await writer?.invoke({});
    });
    await settle(10);
    expect(page.container.querySelector("#out")?.textContent).toBe("2");
    expect(urls[urls.length - 1]).toMatch(/\/fn\/orders\?refresh$/);
    await React.act(async () => {
      await refetch?.();
    });
    expect(page.container.querySelector("#out")?.textContent).toBe("3");
  });

  it("enabled: false sends nothing", async () => {
    const fetcher = vi.fn(async () => fnResponse(1)) as unknown as typeof fetch;
    page = await mount(<Probe enabled={false} />, fetcher);
    await settle(10);
    expect(fetcher).not.toHaveBeenCalled();
  });
});
