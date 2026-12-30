// `ctx.fetch`'s response headers in the testing context, held to the host's
// `fetch_headers.rs` rules.

import { describe, expect, it } from "vitest";
import { createTestContext } from "./context";
import { FETCH_HEADER_MAX_BYTES, responseHeaders } from "./fetch-rules";

const manifest = {
  schemaVersion: 2,
  slug: "fetcher",
  functions: { pull: { route: true } }
};
const canary = () => createTestContext(manifest, { function: "pull" });

describe("ctx.fetch hands back response headers, as the host does", () => {
  it("lowercases names, comma-joins repeats and leaves out cookies, hop-by-hop and proxy headers", async () => {
    const t = canary();
    t.state.fetch.on("https://example.com/h", {
      status: 200,
      body: "[]",
      headers: {
        "Content-Type": "application/json",
        Link: [
          '<https://example.com/h?page=2>; rel="next"',
          '<https://example.com/h?page=5>; rel="last"'
        ],
        "Set-Cookie": ["a=1", "b=2"],
        Connection: "keep-alive, X-Hop",
        "X-Hop": "1",
        "Transfer-Encoding": "chunked",
        Via: "1.1 egress",
        "Retry-After": "3"
      }
    });
    const res = await t.ctx.fetch("https://example.com/h");
    expect(res.headers).toEqual({
      "content-type": "application/json",
      link: '<https://example.com/h?page=2>; rel="next", <https://example.com/h?page=5>; rel="last"',
      "retry-after": "3"
    });
  });

  it("leaves out a header that would pass the cap, whole, and still answers", async () => {
    const t = canary();
    t.state.fetch.on("https://example.com/big", {
      body: "ok",
      headers: { "x-big": "a".repeat(FETCH_HEADER_MAX_BYTES), etag: '"e"' }
    });
    const res = await t.ctx.fetch("https://example.com/big");
    expect(res).toMatchObject({ status: 200, body: "ok", headers: { etag: '"e"' } });
    expect(res.headers).not.toHaveProperty("x-big");
  });
});

describe("responseHeaders", () => {
  it("merges keys that differ only in case, and leaves a fixture without headers empty", () => {
    expect(responseHeaders({ Vary: "accept", vary: ["origin"] })).toEqual({
      vary: "accept, origin"
    });
    expect(responseHeaders(undefined)).toEqual({});
  });

  it("keeps UTF-8 beyond ASCII, as the host does", () => {
    expect(responseHeaders({ "Content-Disposition": 'attachment; filename="café.pdf"' })).toEqual({
      "content-disposition": 'attachment; filename="café.pdf"'
    });
  });
});
