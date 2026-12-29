// The pipelines entry runs where an Oxy Function runs: bundled the way `oxyc publish` bundles a
// function (esbuild, platform neutral) and executed in a bare V8 context with no timers, no
// `TextEncoder` and no `Buffer`. Its module graph must never reach React, the root entry, or the
// custom-app barrel.

import { fileURLToPath } from "node:url";
import vm from "node:vm";
import { build } from "esbuild";
import { describe, expect, it } from "vitest";
import * as pipelines from "./index";

const ENTRY = fileURLToPath(new URL("./index.ts", import.meta.url));

async function bundlePipelines() {
  return build({
    entryPoints: [ENTRY],
    bundle: true,
    format: "iife",
    globalName: "__pipelines",
    platform: "neutral",
    write: false,
    metafile: true,
    logLevel: "silent",
    external: ["react", "react/*", "react-dom", "react-dom/*", "preact", "preact/*"]
  });
}

describe("the pipelines entry", () => {
  it("exports definePipelineSource and its helpers, nothing from React", () => {
    expect(Object.keys(pipelines).sort()).toEqual([
      "CEILING_PIPELINE_PAGE_LIMITS",
      "DEFAULT_PIPELINE_PAGE_LIMITS",
      "PipelineSourceError",
      "checkPipelinePage",
      "definePipelineSource",
      "enforcedPipelineLimits",
      "pipelineRefusal",
      "resolvePipelineLimits",
      "utf8Length"
    ]);
  });

  it("has a module graph with no React, no root entry and no custom-app barrel", async () => {
    const bundled = await bundlePipelines();
    const inputs = Object.keys(bundled.metafile.inputs);
    expect(inputs.some((file) => /custom-app\/(index|react)|src\/(index|react)\./.test(file))).toBe(
      false
    );
    for (const input of Object.values(bundled.metafile.inputs))
      expect(input.imports.filter((i) => i.external)).toEqual([]);
    expect(bundled.outputFiles[0].text).not.toMatch(/react|preact/i);
  });

  it("answers a page in a bare context with no Node, DOM or timer globals", async () => {
    const bundled = await bundlePipelines();
    // The isolate defines `Response`; nothing else this entry could reach for.
    const context = vm.createContext({ Response });
    const hostOnly = vm.runInContext(
      `["Buffer", "process", "TextEncoder", "TextDecoder", "setTimeout", "AbortController", "document", "window"]
        .filter((name) => typeof globalThis[name] !== "undefined")`,
      context
    );
    expect(hostOnly).toEqual([]);
    vm.runInContext(bundled.outputFiles[0].text, context);
    const body = JSON.stringify({
      resource: "items",
      cursor: { at: 1 },
      limits: { cursorBytes: 64 }
    });
    const res: Response = await vm.runInContext(
      `__pipelines.definePipelineSource({
         resources: { items: (ctx, { cursor }) => ({ records: [{ id: cursor.at, name: "é" }], cursor: { at: cursor.at + 1 }, hasMore: false }) }
       })({ method: "POST", headers: {}, body: ${JSON.stringify(body)} }, {})`,
      context
    );
    expect(await res.json()).toEqual({
      records: [{ id: 1, name: "é" }],
      cursor: { at: 2 },
      hasMore: false
    });
  });
});
