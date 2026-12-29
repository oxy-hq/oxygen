/**
 * Real git repositories in a scratch folder, for the tests of `oxyc sdk upgrade`.
 * Importing this removes them when the file's tests are done.
 */

import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { afterAll } from "vitest";

const SCRATCH: string[] = [];
afterAll(() => {
  for (const dir of SCRATCH) rmSync(dir, { recursive: true, force: true });
});
export function scratch(): string {
  const dir = mkdtempSync(join(tmpdir(), "oxyc-sdk-"));
  SCRATCH.push(dir);
  return dir;
}

export function git(dir: string, ...args: string[]): string {
  const result = spawnSync("git", args, {
    cwd: dir,
    encoding: "utf8",
    env: { ...process.env, GIT_CONFIG_GLOBAL: "/dev/null", GIT_CONFIG_NOSYSTEM: "1" }
  });
  if (result.status !== 0) throw new Error(`git ${args.join(" ")}: ${result.stderr}`);
  return result.stdout.trim();
}

export function commit(dir: string, files: Record<string, string>): string {
  for (const [path, content] of Object.entries(files)) {
    mkdirSync(dirname(join(dir, path)), { recursive: true });
    writeFileSync(join(dir, path), content);
  }
  git(dir, "add", "--all");
  git(dir, "commit", "--quiet", "--message", "change");
  return git(dir, "rev-parse", "HEAD");
}

export function repoAt(dir: string): string {
  mkdirSync(dir, { recursive: true });
  git(dir, "init", "--quiet", "--initial-branch=main");
  git(dir, "config", "user.name", "Test");
  git(dir, "config", "user.email", "test@oxy.test");
  git(dir, "config", "commit.gpgsign", "false");
  return dir;
}

/** A `package.json` that uses the SDK. */
export const pkg = (spec: string, scripts: Record<string, string> = {}) =>
  `${JSON.stringify({ scripts, dependencies: { "@oxy-hq/sdk": spec } }, null, 4)}\n`;
