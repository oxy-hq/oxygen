/**
 * The clone of an app's repository on a later run: after a fix was committed in
 * it, and while other apps are being opened from this same process.
 */

import { spawnSync } from "node:child_process";
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { placesIn, type Source } from "./places.js";
import {
  commitsBehind,
  committedFile,
  ensureBefore,
  unreleasedFiles,
  workspaceAround
} from "./workcopy.js";

let dir: string;
let root: string;
let live: string;

function git(cwd: string, ...args: string[]): string {
  const who = ["-c", "user.name=T", "-c", "user.email=t@oxy.test", "-c", "commit.gpgsign=false"];
  const result = spawnSync("git", [...who, ...args], { cwd, encoding: "utf8" });
  if (result.status !== 0) throw new Error(result.stderr);
  return result.stdout.trim();
}

function commit(cwd: string, files: Record<string, string>): string {
  for (const [path, content] of Object.entries(files)) writeFileSync(join(cwd, path), content);
  git(cwd, "add", "--all");
  git(cwd, "commit", "--quiet", "--message", "change");
  return git(cwd, "rev-parse", "HEAD");
}

const pkg = (spec: string) => JSON.stringify({ dependencies: { "@oxy-hq/sdk": spec } });

/** A clone of a repository with one app in it, live from its only commit. */
beforeEach(() => {
  dir = realpathSync(mkdtempSync(join(tmpdir(), "oxyc-clone-")));
  const origin = join(dir, "origin");
  mkdirSync(origin);
  git(origin, "init", "--quiet", "--initial-branch=main");
  live = commit(origin, {
    "oxy-app.json": JSON.stringify({ slug: "store", orgSlug: "acme" }),
    "package.json": pkg("^2.36.0"),
    "app.ts": "1"
  });
  root = join(dir, "clone");
  git(dir, "clone", "--quiet", origin, root);
});
afterEach(() => {
  vi.unstubAllEnvs();
  rmSync(dir, { recursive: true, force: true });
});

const find = () => {
  const store = { id: "1", org_slug: "acme", slug: "store" };
  const sources: Source[] = [{ app: store, repo: "oxy-hq/shop", sha: live }];
  return placesIn(root, sources, "2.39.0", (path) => committedFile(root, path));
};

describe("a clone the upgrade and its fix were committed in", () => {
  beforeEach(() => {
    git(root, "checkout", "--quiet", "-b", "sdk-2-39");
    commit(root, { "package.json": pkg("^2.39.0"), "app.ts": "fixed" });
  });

  it("is still upgraded and tested, not already there", () => {
    expect(find()).toMatchObject({ places: [{ dir: ".", from: "^2.36.0" }], skips: [] });
  });

  it("is compared with the code before the fix", async () => {
    const before = join(dir, "before");
    expect(await ensureBefore(root, before)).toBe(true);
    expect(readFileSync(join(before, "app.ts"), "utf8")).toBe("1");
  });

  it("does not count the fix as work that is not live yet", async () => {
    expect(await unreleasedFiles(root, ["."], live)).toBe(0);
  });

  it("is already there once that is merged", async () => {
    git(join(dir, "origin"), "fetch", "--quiet", root, "sdk-2-39:merged");
    git(join(dir, "origin"), "merge", "--quiet", "merged");
    expect(await commitsBehind(root)).toBe(0);
    expect(find()).toMatchObject({ places: [], skips: [{ reason: "already_there" }] });
  });

  it("does not say it is the latest when the remote cannot be asked", async () => {
    git(root, "remote", "set-url", "origin", join(dir, "gone"));
    expect(await commitsBehind(root)).toBeUndefined();
  });

  it("makes the unchanged copy again when the branch took in a newer main", async () => {
    const before = join(dir, "before");
    await ensureBefore(root, before);
    writeFileSync(join(before, "left-by-a-run"), "");
    await ensureBefore(root, before);
    expect(existsSync(join(before, "left-by-a-run"))).toBe(true);
    commit(join(dir, "origin"), { "other.ts": "1" });
    expect(await commitsBehind(root)).toBe(1);
    git(root, "merge", "--quiet", "--no-edit", "origin/main");
    expect(await ensureBefore(root, before)).toBe(true);
    expect(existsSync(join(before, "other.ts"))).toBe(true);
    expect(existsSync(join(before, "left-by-a-run"))).toBe(false);
  });
});

it("does not stand still while git works: the apps being opened are served from here", async () => {
  const real = spawnSync("sh", ["-c", "command -v git"], { encoding: "utf8" }).stdout.trim();
  mkdirSync(join(dir, "bin"));
  // Slow at what may go to the network, as it is there.
  writeFileSync(
    join(dir, "bin/git"),
    `#!/bin/sh\ncase "$*" in *" fetch "*|*" cat-file "*|*" worktree add "*) sleep 0.4;; esac\nexec '${real}' "$@"\n`
  );
  chmodSync(join(dir, "bin/git"), 0o755);
  vi.stubEnv("PATH", `${join(dir, "bin")}:${process.env.PATH}`);
  const work = {
    commitsBehind: () => commitsBehind(root),
    unreleasedFiles: () => unreleasedFiles(root, ["."], "0".repeat(40)),
    ensureBefore: () => ensureBefore(root, join(dir, "before"))
  };
  for (const [name, run] of Object.entries(work)) {
    let last = Date.now();
    let longest = 0;
    const tick = () => {
      longest = Math.max(longest, Date.now() - last);
      last = Date.now();
    };
    const timer = setInterval(tick, 10);
    const started = Date.now();
    await run();
    tick();
    clearInterval(timer);
    expect(Date.now() - started, name).toBeGreaterThanOrEqual(400);
    expect(longest, name).toBeLessThan(350);
  }
});

it("runs none of the repository's git hooks, which would have the person's tokens", async () => {
  mkdirSync(join(root, ".hooks"));
  const ran = join(dir, "ran");
  writeFileSync(join(root, ".hooks/post-checkout"), `#!/bin/sh\ntouch '${ran}'\nexit 1\n`);
  chmodSync(join(root, ".hooks/post-checkout"), 0o755);
  // What a `prepare` script does when the app is installed.
  git(root, "config", "core.hooksPath", join(root, ".hooks"));
  expect(await ensureBefore(root, join(dir, "before"))).toBe(true);
  expect(existsSync(ran)).toBe(false);
});

it("finds the pnpm workspace a folder is inside of", () => {
  const deep = join(dir, "a/b/not/made/yet");
  expect(workspaceAround(deep)).toBeUndefined();
  writeFileSync(join(dir, "pnpm-workspace.yaml"), "");
  expect(workspaceAround(deep)).toBe(dir);
});
