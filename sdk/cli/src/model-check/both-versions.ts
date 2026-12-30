/**
 * This folder and the live version, side by side.
 *
 * What was merged since this branch started is taken in: it is no change of
 * this branch, and must not look like one that takes it back.
 */

import { spawnSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { join, resolve } from "node:path";
import { CliError, ExitCode } from "../util/errors.js";
import { askGit, filesAt, git, listed, namesIn, treeNow } from "./repository.js";
import type { SourceFiles } from "./run/resolve.js";

export interface Both {
  /** The live version. */
  live: SourceFiles;
  /** The same with the changes of this folder on top. */
  now: SourceFiles;
  /** The commit this branch began at. Absent when this clone does not go back that far. */
  start?: string;
  /** Every file changed since then, of any kind: styles, pictures and tests too. */
  touched: string[];
  /** How many commits of the live version this branch does not have yet. */
  behind: number;
  /** Files that git cannot merge by itself. The lines of this branch are taken there. */
  clashes: string[];
  /** When this folder last heard what is live, as far as git knows. */
  fetched?: string;
}

function commitOf(top: string, name: string): string {
  const commit = askGit(top, ["rev-parse", "--verify", "--quiet", `${name}^{commit}`]);
  if (commit) return commit.toString().trim();
  throw new CliError(`there is no \`${name}\` here to compare with`, {
    code: ExitCode.NOT_FOUND,
    remedy: "git fetch origin, or name another version with --against"
  });
}

/** When a fetch last brought what is live. Each worktree writes down its own ones, and all share what came. */
function lastFetch(top: string, against: string): string | undefined {
  const common = resolve(top, git(top, ["rev-parse", "--git-common-dir"]).toString().trim());
  const others = join(common, "worktrees");
  const names = existsSync(others) ? readdirSync(others) : [];
  const line = `branch '${against.replace("origin/", "")}' of `;
  return [common, ...names.map((name) => join(others, name))]
    .map((folder) => join(folder, "FETCH_HEAD"))
    .filter((file) => existsSync(file) && readFileSync(file, "utf8").includes(line))
    .map((file) => statSync(file).mtime.toISOString())
    .sort()
    .at(-1);
}

/** What git makes of two commits: a tree, and a line for each side of a file that it cannot decide. */
function merged(top: string, own: string, commit: string, against: string): string[] {
  const how = ["-c", "merge.conflictStyle=merge", "-c", "merge.directoryRenames=true"];
  const what = ["merge-tree", "--write-tree", "--no-messages", "-z", own, commit];
  const { status, stdout } = spawnSync("git", [...how, ...what], { cwd: top, maxBuffer: 1 << 30 });
  if (status === 0 || status === 1) return namesIn(stdout);
  throw new CliError(`git cannot put this branch on top of ${against}`, {
    code: ExitCode.FAILURE,
    remedy: `take git 2.38 or newer, or merge ${against} into the branch first`
  });
}

/** Where both changed the same lines, git writes down both, first those of this folder. */
const BOTH = /^<{7} [^\n]*\n([\s\S]*?)^={7}\r?\n[\s\S]*?^>{7} [^\n]*\n/gm;

/** What git cannot decide is as this folder has it: its lines, or no file at all. */
function decided(files: SourceFiles, sides: readonly string[]): Pick<Both, "now" | "clashes"> {
  const split = sides.map((side) => side.split(/ ([123])\t/));
  const open = new Set(split.map(([, , path = ""]) => path));
  const own = new Set(split.flatMap(([, side, path = ""]) => (side === "2" ? [path] : [])));
  const has = (path: string): boolean => files.has(path) && (own.has(path) || !open.has(path));
  const read = (path: string): string | undefined => {
    const text = has(path) ? files.read(path) : undefined;
    return open.has(path) ? text?.replace(BOTH, "$1") : text;
  };
  const paths = files.paths().filter(has);
  return { now: { has, paths: () => paths, read }, clashes: listed([...open]) };
}

const AUTHOR = ["-c", "user.name=oxyc", "-c", "user.email=oxyc"];

export function bothVersions(top: string, against: string): Both {
  const commit = commitOf(top, against);
  const ask = (...args: string[]): string | undefined => askGit(top, args)?.toString().trim();
  // A repository that was only just begun has no commit of its own.
  const head = ask("rev-parse", "--verify", "--quiet", "HEAD") ?? commit;
  const start = ask("merge-base", head, commit);
  const changed = git(top, ["diff", "--name-only", "--no-renames", "-z", start ?? commit]);
  const added = git(top, ["ls-files", "-z", "--others", "--exclude-standard"]);
  const behind = start ? Number(ask("rev-list", "--count", `${head}..${commit}`)) : 0;
  const tree = treeNow(top, head, namesIn(added));
  const texts = new Map<string, string>();
  const known = {
    live: filesAt(top, commit, texts),
    start,
    touched: namesIn(changed, added),
    behind,
    fetched: lastFetch(top, against)
  };
  if (behind === 0) return { ...known, now: filesAt(top, tree, texts), clashes: [] };
  const own = git(top, [...AUTHOR, "commit-tree", tree, "-p", head, "-m", "this folder"]);
  const [both = "", ...sides] = merged(top, own.toString().trim(), commit, against);
  return { ...known, ...decided(filesAt(top, both, texts), sides) };
}
