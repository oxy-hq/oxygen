// The mail entry runs where an Oxy Function runs: bundled the way `oxyc publish` bundles a function
// (esbuild, platform neutral) and executed in a bare V8 context. The root entry pulls in React,
// which throws `process is not defined` there, so this entry's module graph must never reach React,
// the root entry, or the custom-app barrel (which re-exports hooks and components).

import { fileURLToPath } from "node:url";
import vm from "node:vm";
import { build } from "esbuild";
import { describe, expect, it } from "vitest";
import * as mail from "./index";

const ENTRY = fileURLToPath(new URL("./index.ts", import.meta.url));

async function bundleMail() {
  return build({
    entryPoints: [ENTRY],
    bundle: true,
    format: "iife",
    globalName: "__mail",
    platform: "neutral",
    write: false,
    metafile: true,
    logLevel: "silent",
    // Marked external so a stray import shows up in the output instead of failing to resolve.
    external: ["react", "react/*", "react-dom", "react-dom/*", "preact", "preact/*"]
  });
}

describe("the mail entry", () => {
  it("exports mailFromRequest and nothing from React", () => {
    expect(Object.keys(mail).sort()).toEqual(["mailFromRequest"]);
  });

  it("has a module graph with no React, no root entry and no custom-app barrel", async () => {
    const bundled = await bundleMail();
    const inputs = Object.keys(bundled.metafile.inputs);
    expect(inputs.some((file) => /custom-app\/(index|react)|src\/(index|react)\./.test(file))).toBe(
      false
    );
    for (const input of Object.values(bundled.metafile.inputs))
      expect(input.imports.filter((i) => i.external)).toEqual([]);
    expect(bundled.outputFiles[0].text).not.toMatch(/react|preact/i);
  });

  it("runs in a bare context with no Node or DOM globals", async () => {
    const bundled = await bundleMail();
    const context = vm.createContext({});
    vm.runInContext("delete globalThis.console", context);
    const hostOnly = vm.runInContext(
      `["Buffer", "process", "TextEncoder", "TextDecoder", "console", "document", "window"]
        .filter((name) => typeof globalThis[name] !== "undefined")`,
      context
    );
    expect(hostOnly).toEqual([]);
    vm.runInContext(bundled.outputFiles[0].text, context);
    const body = JSON.stringify({ _trigger: "mail", mail: { id: "m_1" } });
    const got = vm.runInContext(
      `JSON.stringify(__mail.mailFromRequest({ body: ${JSON.stringify(body)} }))`,
      context
    );
    expect(got).toBe(JSON.stringify({ id: "m_1" }));
    expect(vm.runInContext(`__mail.mailFromRequest({ body: "nope" })`, context)).toBeNull();
  });
});
