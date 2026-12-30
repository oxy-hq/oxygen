/** A long answer of the built program, in a pipe: what `process.exit` finds waiting there is lost. */

import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { expect, it } from "vitest";
import { CLI_KILL_TIMEOUT_MS, CLI_TEST_TIMEOUT_MS } from "./testing/cli-child.js";
import { ExitCode } from "./util/errors.js";

const BIN = resolve(import.meta.dirname, "..", "dist", "main.mjs");

it("is whole, when the command ends with an error too", { timeout: CLI_TEST_TIMEOUT_MS }, () => {
  const cwd = mkdtempSync(join(tmpdir(), "oxyc-long-answer-"));
  const views = join(cwd, "semantics", "views");
  mkdirSync(views, { recursive: true });
  writeFileSync(join(cwd, "config.yml"), "databases: []\nmodels: []\n");
  for (let nth = 0; nth < 300; nth += 1) {
    const wrong = `name: view_${nth}\nentities: 5\ndimensions: 7\n`;
    writeFileSync(join(views, `view_${nth}.view.yml`), wrong);
  }
  const options = { cwd, encoding: "utf8", timeout: CLI_KILL_TIMEOUT_MS } as const;
  const { status, stdout } = spawnSync(process.execPath, [BIN, "validate", "--json"], options);
  expect(status).toBe(ExitCode.CHECK_FAILED);
  // On a Mac a pipe takes 64 KB at a time.
  expect(stdout.length).toBeGreaterThan(65_536);
  expect(() => JSON.parse(stdout)).not.toThrow();
});
