/**
 * The `{ files }` rows of the Oxy Functions lint, kept beside
 * `function-lint.test.ts`: an app call that sends files reads them from this
 * app's storage, so the function needs `storage.read` as well as `calls`.
 */

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterAll, describe, expect, it } from "vitest";

import { lintAppFunctions } from "./function-lint.js";

const roots: string[] = [];
afterAll(() => {
  for (const root of roots) rmSync(root, { recursive: true, force: true });
});

/** The findings for a function that makes one app call with `options`. */
function lint(options: string, spec: object = {}, member = "send") {
  const dir = mkdtempSync(join(tmpdir(), "oxyc-lint-files-"));
  roots.push(dir);
  mkdirSync(join(dir, "functions"));
  writeFileSync(
    join(dir, "functions/f.ts"),
    `export default async (req, ctx) => {
  await ctx.apps.${member}("a", "b", { files: 1 }, ${options});
};`
  );
  const manifest = {
    calls: { a: ["b"] },
    functions: { f: { entry: "functions/f.ts", ...spec } }
  };
  return lintAppFunctions(dir, manifest).issues;
}

describe("files sent with an app call", () => {
  it("need storage.read, however they are written", () => {
    for (const options of ["{ files: [key] }", "{ files }", "{ key: k(1, 2), files: keys }"]) {
      for (const member of ["call", "send"]) {
        const issues = lint(options, {}, member);
        expect(issues, options).toHaveLength(1);
        expect(issues[0]).toMatchObject({ level: "error", path: "line 2" });
        expect(issues[0]?.message).toContain("`storage.read`");
        expect(issues[0]?.message).toContain("functions.f");
      }
      expect(lint(options, { storage: { read: true } }), options).toEqual([]);
    }
  });

  it("are not a body's field, an empty list or an option of another name", () => {
    for (const options of ["{}", "{ files: [] }", "{ key: files }", "{ profiles: x }", "opts"]) {
      expect(lint(options), options).toEqual([]);
    }
  });
});
