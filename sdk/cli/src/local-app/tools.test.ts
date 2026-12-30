import { mkdtempSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BUSY_MACHINE } from "../testing/own-app.js";
import { loadTool, TOOLS, type Tool, toolFile } from "./tools.js";

vi.setConfig(BUSY_MACHINE);

const manifest = JSON.parse(readFileSync(new URL("../../package.json", import.meta.url), "utf8"));

describe("the packages fetched on demand", () => {
  it.each(TOOLS)("$name is tested at the version a person gets", ({ name, version }) => {
    expect(manifest.devDependencies[name]).toBe(version);
  });

  it.each(TOOLS)("$name is no dependency of oxyc itself", ({ name }) => {
    expect(manifest.dependencies[name]).toBeUndefined();
  });

  it.each(TOOLS)("$name is loaded by the file that its name leads to", async (tool) => {
    expect(await loadTool(tool)).toBe(await import(/* @vite-ignore */ tool.name));
  });

  let at = "";
  /** Looks for one in an empty cache, with an `npm` that does what `script` says. */
  const got = (script: string, native?: string): string => {
    at = mkdtempSync(join(tmpdir(), "tools-"));
    writeFileSync(join(at, "npm"), `#!/bin/sh\n${script}\n`, { mode: 0o755 });
    vi.stubEnv("OXYC_CACHE_DIR", at);
    vi.stubEnv("PATH", `${at}:${process.env.PATH}`);
    const tool = { name: "shelf", version: "1.0.0", entry: "a.js", what: "a tool", size: "1 KB" };
    const file = toolFile({ ...tool, native }, "a.js");
    return readFileSync(file, "utf8") + readdirSync(join(at, "tools")).join();
  };
  afterEach(() => vi.unstubAllEnvs());

  it("are taken from another `oxyc` that got them first, and nothing half done stays", () => {
    const put = "mkdir -p node_modules/shelf; echo $PWD > node_modules/shelf/a.js";
    const theirs = got(`${put}; mkdir ../shelf_1.0.0; cd ../shelf_1.0.0; ${put}`);
    expect(theirs).toMatch(/\/shelf_1\.0\.0\nshelf_1\.0\.0$/);
  });

  it("are whole only with the part for this machine, which npm says nothing of when it fails", () => {
    const put = "mkdir -p node_modules/shelf; echo here > node_modules/shelf/a.js";
    const older = `mkdir -p ../shelf_1.0.0; cp -R package.json ../shelf_1.0.0; ${put}`;
    expect(() => got(older, "shelf-arm")).toThrow(
      expect.objectContaining({ code: 7, detail: "npm left out shelf-arm" })
    );
    expect(readdirSync(join(at, "tools"))).toEqual(["shelf_1.0.0"]);
    for (const libc of ["", "-musl"])
      expect(got(`${older}; mkdir node_modules/shelf-arm${libc}`, "shelf-arm")).toBe(
        "here\nshelf-arm_1.0.0,shelf_1.0.0"
      );
  });

  it("name what npm comes with when it is not there", () => {
    const withoutNpm = () => {
      vi.stubEnv("OXYC_CACHE_DIR", mkdtempSync(join(tmpdir(), "tools-")));
      vi.stubEnv("PATH", "/nowhere");
      toolFile({ ...(TOOLS[0] as Tool), version: "0.0.0" }, "a.js");
    };
    expect(withoutNpm).toThrow(expect.objectContaining({ hint: expect.stringMatching(/Node/) }));
  });

  it("say by the exit code whether to try again when they cannot be had", () => {
    for (const [cause, code] of Object.entries({ ENOTFOUND: 7, ENOSPC: 1 })) {
      const failing = () => got(`echo "npm error code ${cause}" >&2; exit 1`);
      expect(failing).toThrow(expect.objectContaining({ code }));
    }
  });
});
