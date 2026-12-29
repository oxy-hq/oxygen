/**
 * The clones an upgrade works in.
 *
 * ITS OWN, never a checkout the person already has: that one may hold
 * uncommitted work, and an upgrade edits files and reinstalls packages.
 *
 * A clone that is already here is kept as it is. Fixes for an app the upgrade
 * broke are made in it, so a second run must test them and not wipe them.
 */

import { execFile, spawnSync } from "node:child_process";
import { existsSync, renameSync, rmSync } from "node:fs";
import { rm } from "node:fs/promises";
import { devNull } from "node:os";
import { dirname, join, relative } from "node:path";
import { ghAvailable } from "../github/gh.js";
import { quote, type Run, type StepRun } from "./exec.js";

interface Answer {
  ok: boolean;
  out: string;
}

const MAX_BUFFER = 64 * 1024 * 1024;

/**
 * No hooks. An app's install may turn on the ones its repository commits, and
 * `git worktree add` runs `post-checkout`: with the person's tokens, which no
 * step gets, and with a failure of the hook read as git's.
 */
const NO_HOOKS = ["-c", `core.hooksPath=${devNull}`];

/** For a question the clone answers by itself, at once. */
function git(cwd: string, ...args: string[]): Answer {
  const result = spawnSync("git", [...NO_HOOKS, ...args], {
    cwd,
    encoding: "utf8",
    maxBuffer: MAX_BUFFER
  });
  return { ok: result.status === 0, out: result.stdout ?? "" };
}

/**
 * For one that may go to the network. This process also serves the pages other
 * apps are being opened from: while it stands still for git, those pages do not
 * load, and an app nothing is wrong with is reported broken.
 */
function slowGit(cwd: string, ...args: string[]): Promise<Answer> {
  return new Promise((resolve) => {
    const options = { cwd, encoding: "utf8", maxBuffer: MAX_BUFFER } as const;
    execFile("git", [...NO_HOOKS, ...args], options, (error, out) =>
      resolve({ ok: error === null, out })
    );
  });
}

/**
 * `git clone`, file contents on demand: history is needed, old blobs are not.
 *
 * Under another name until it is whole. A clone that was interrupted has a
 * `.git` too, and the next run would keep it and read its missing files as
 * apps that do not exist.
 */
export async function ensureClone(
  run: Run,
  slug: string,
  dest: string,
  log: string
): Promise<StepRun> {
  if (existsSync(join(dest, ".git"))) return { ok: true, seconds: 0, log };
  const partial = `${dest}.partial`;
  rmSync(partial, { recursive: true, force: true });
  const command = ghAvailable()
    ? `gh repo clone ${quote(slug)} ${quote(partial)} -- --filter=blob:none`
    : `git clone --filter=blob:none ${quote(`https://github.com/${slug}.git`)} ${quote(partial)}`;
  // Runs nothing of the repository, and may need the person's `GH_TOKEN`.
  const cloned = await run(command, dirname(dest), log, { env: process.env });
  if (cloned.ok) renameSync(partial, dest);
  return cloned;
}

/**
 * The commit of the default branch the clone is on. Not `HEAD`: a fix gets
 * committed on its way to a pull request, and `HEAD` has the new SDK from then
 * on. Read from there, the app is "already there" and is never tested again.
 */
function baseOf(root: string): string {
  const base = git(root, "merge-base", "HEAD", "origin/HEAD");
  return base.ok ? base.out.trim() : "HEAD";
}

/** A file as the default branch has it. */
export function committedFile(root: string, path: string): string | undefined {
  const shown = git(root, "show", `${baseOf(root)}:${path.replace(/^\.\//, "")}`);
  return shown.ok ? shown.out : undefined;
}

/** The commit an app is upgraded from. */
export const startCommit = (root: string): string =>
  git(root, "rev-parse", baseOf(root)).out.trim();

/**
 * How many commits the remote's default branch has that this clone does not.
 * `undefined` when the remote cannot be reached: not zero, it may be any number.
 */
export async function commitsBehind(root: string): Promise<number | undefined> {
  if (!(await slowGit(root, "fetch", "--quiet", "origin")).ok) return undefined;
  const count = git(root, "rev-list", "--count", "HEAD..origin/HEAD");
  return count.ok ? Number(count.out.trim()) : undefined;
}

/**
 * How many files in `dirs`, the app's and those of the packages in it, differ
 * between what is live and the default branch.
 *
 * Contents, not ancestry: a build published from a branch that was then
 * squash-merged is not an ancestor of anything, and nothing differs. What the
 * upgrade edits is not in it: both sides are commits. `undefined` when the live
 * commit cannot be fetched, which is not the same as zero.
 */
export async function unreleasedFiles(
  root: string,
  dirs: string[],
  sha: string
): Promise<number | undefined> {
  // A partial clone goes and fetches a commit it is asked about and does not have.
  if (!(await slowGit(root, "cat-file", "-e", `${sha}^{commit}`)).ok) {
    await slowGit(root, "fetch", "--quiet", "origin", sha);
  }
  const range = [sha, baseOf(root)];
  const diff = await slowGit(root, "diff", "--name-only", "--no-renames", ...range, "--", ...dirs);
  if (!diff.ok) return undefined;
  return diff.out.split("\n").filter(Boolean).length;
}

/**
 * The unchanged code beside the clone, at the commit the clone started from.
 *
 * One left by an earlier run is kept only when it is that commit: the clone may
 * have been pulled or made again since, and an app compared with an older one
 * of itself has changed for reasons that are not the SDK's.
 */
export async function ensureBefore(root: string, dest: string): Promise<boolean> {
  const wanted = startCommit(root);
  if (existsSync(dest)) {
    const has = git(dest, "rev-parse", "HEAD");
    if (has.ok && has.out.trim() === wanted) return true;
    await rm(dest, { recursive: true, force: true });
  }
  git(root, "worktree", "prune");
  return (await slowGit(root, "worktree", "add", "--detach", "--force", dest, wanted)).ok;
}

/**
 * Where `pnpm install` runs for an app: the nearest folder up to the repository
 * root that is a workspace, or else the app's own. A lockfile further up does
 * not count: without a workspace pnpm installs that folder and not the app.
 */
export function installRoot(root: string, dir: string): string {
  let at = join(root, dir);
  for (;;) {
    if (existsSync(join(at, "pnpm-workspace.yaml"))) return relative(root, at) || ".";
    if (relative(root, at) === "") return dir;
    at = dirname(at);
  }
}

/**
 * The pnpm workspace `dir` is inside of. `pnpm install` climbs until it finds
 * one, so in a clone that has none of its own it would install the project
 * around it, which is the person's.
 */
export function workspaceAround(dir: string): string | undefined {
  for (let at = dir; ; at = dirname(at)) {
    if (existsSync(join(at, "pnpm-workspace.yaml"))) return at;
    if (dirname(at) === at) return undefined;
  }
}
