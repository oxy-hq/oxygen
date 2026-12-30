// The sources entry runs where an Oxy Function runs: bundled the way `oxyc publish` bundles a
// function (esbuild, platform neutral) and executed in a bare V8 context with no timers, no
// `TextEncoder`, no `URL` and no `Buffer`. Its module graph must never reach React, the root entry,
// or the custom-app barrel.

import { fileURLToPath } from "node:url";
import vm from "node:vm";
import { build } from "esbuild";
import { describe, expect, it } from "vitest";
import * as sources from "./index";

const ENTRY = fileURLToPath(new URL("./index.ts", import.meta.url));
const PIPELINES = fileURLToPath(new URL("../pipelines/index.ts", import.meta.url));

/** A function bundle that imports both entries, as an app's source function would. */
async function bundleSourceFunction() {
  return build({
    stdin: {
      contents: `export * as sources from ${JSON.stringify(ENTRY)}; export * as pipelines from ${JSON.stringify(PIPELINES)};`,
      resolveDir: fileURLToPath(new URL(".", import.meta.url)),
      loader: "ts"
    },
    bundle: true,
    format: "iife",
    globalName: "__fn",
    platform: "neutral",
    write: false,
    metafile: true,
    logLevel: "silent",
    external: ["react", "react/*", "react-dom", "react-dom/*", "preact", "preact/*"]
  });
}

describe("the sources entry", () => {
  it("exports the sources and nothing from React", () => {
    expect(Object.keys(sources).sort()).toEqual([
      "GITHUB_RESOURCES",
      "RetryableSourceError",
      "SLACK_RESOURCES",
      "TRANSIENT_STATUSES",
      "githubSource",
      "restSource",
      "slackSource",
      "slackTs"
    ]);
  });

  it("has a module graph with no React, no root entry and no custom-app barrel", async () => {
    const bundled = await bundleSourceFunction();
    const inputs = Object.keys(bundled.metafile.inputs);
    expect(inputs.some((file) => /custom-app\/(index|react)|src\/(index|react)\./.test(file))).toBe(
      false
    );
    for (const input of Object.values(bundled.metafile.inputs))
      expect(input.imports.filter((i) => i.external)).toEqual([]);
    expect(bundled.outputFiles[0].text).not.toMatch(/react|preact/i);
  });

  it("pulls GitHub pages in a bare context with no Node, DOM, URL or timer globals", async () => {
    const bundled = await bundleSourceFunction();
    const context = vm.createContext({ Response });
    const hostOnly = vm.runInContext(
      `["Buffer", "process", "TextEncoder", "TextDecoder", "URL", "URLSearchParams", "Headers", "setTimeout", "AbortController", "document", "window"]
        .filter((name) => typeof globalThis[name] !== "undefined")`,
      context
    );
    expect(hostOnly).toEqual([]);
    vm.runInContext(bundled.outputFiles[0].text, context);
    // A ctx with only what the isolate gives a source: env and fetch (status + body).
    const run = vm.runInContext(
      `(async () => {
        const urls = [];
        const ctx = {
          env: { GITHUB_TOKEN: "t" },
          fetch: async (url) => {
            urls.push(url);
            const page = Number(/[?&]page=(\\d+)/.exec(url)[1]);
            const rows = page === 1 ? [{ id: 1, updated_at: "2026-01-01T00:00:00Z" }, { id: 2, updated_at: "2026-01-02T00:00:00Z" }] : [];
            return { status: 200, body: JSON.stringify(rows) };
          }
        };
        const handler = __fn.pipelines.definePipelineSource({
          timeoutSeconds: 300,
          ...__fn.sources.githubSource({ owner: "acme", repo: "web", resources: ["issues"] })
        });
        const body = JSON.stringify({ resource: "issues", cursor: null, limits: { recordsPerPage: 2 } });
        const res = await handler({ method: "POST", headers: {}, body }, ctx);
        return { page: await res.json(), urls };
      })()`,
      context
    );
    const { page, urls } = (await run) as { page: unknown; urls: string[] };
    expect(page).toEqual({
      records: [
        { id: 1, updated_at: "2026-01-01T00:00:00Z" },
        { id: 2, updated_at: "2026-01-02T00:00:00Z" }
      ],
      cursor: { since: "2026-01-02T00:00:00Z", page: 1 },
      hasMore: true
    });
    expect(urls).toEqual([
      "https://api.github.com/repos/acme/web/issues?state=all&sort=updated&direction=asc&page=1&per_page=2"
    ]);
  });
});
