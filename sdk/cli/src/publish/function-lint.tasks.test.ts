/**
 * The `ctx.tasks.enqueue` rows of the Oxy Functions lint, kept beside
 * `function-lint.test.ts`: an enqueue naming a function this manifest lacks,
 * or one not marked `"task": true`, is the host's `TaskRefused`.
 */

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { afterAll, describe, expect, it } from "vitest";

import { lintAppFunctions } from "./function-lint.js";

const SCRATCH: string[] = [];
afterAll(() => {
  for (const dir of SCRATCH) rmSync(dir, { recursive: true, force: true });
});

function tmpApp(files: Record<string, string>, manifest: Record<string, unknown>) {
  const dir = mkdtempSync(join(tmpdir(), "oxyc-fn-lint-tasks-"));
  SCRATCH.push(dir);
  for (const [rel, content] of Object.entries(files)) {
    mkdirSync(dirname(join(dir, rel)), { recursive: true });
    writeFileSync(join(dir, rel), content);
  }
  return { dir, manifest };
}

describe("tasks", () => {
  const enqueue = (target: string): string =>
    `export default async (req, ctx) => { await ctx.tasks.enqueue(${target}, { key: "k" }); };`;

  it("is silent for a target marked task", () => {
    const { dir, manifest } = tmpApp(
      { "functions/f.ts": enqueue('"run-pipeline"') },
      { functions: { f: { entry: "functions/f.ts" }, "run-pipeline": { task: true } } }
    );
    expect(lintAppFunctions(dir, manifest).issues).toEqual([]);
  });

  it("flags a target not marked task, and one the manifest lacks", () => {
    for (const [functions, words] of [
      [{ "run-pipeline": { route: true } }, 'run-pipeline is not marked "task": true'],
      [{}, "has no function run-pipeline"]
    ] as const) {
      const { dir, manifest } = tmpApp(
        { "functions/f.ts": enqueue('"run-pipeline"') },
        { functions: { f: { entry: "functions/f.ts" }, ...functions } }
      );
      const { issues } = lintAppFunctions(dir, manifest);
      expect(issues).toHaveLength(1);
      expect(issues[0]?.rule).toBe("capability");
      expect(issues[0]?.level).toBe("error");
      expect(issues[0]?.message).toContain("TaskRefused");
      expect(issues[0]?.message).toContain(words);
    }
  });

  it("does not guess at a non-literal target", () => {
    const { dir, manifest } = tmpApp(
      { "functions/f.ts": enqueue("name") },
      { functions: { f: { entry: "functions/f.ts" } } }
    );
    expect(lintAppFunctions(dir, manifest).issues).toEqual([]);
  });
});
