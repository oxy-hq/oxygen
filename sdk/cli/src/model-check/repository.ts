/** The files of a repository: as they are in the folder now, or in one commit. */

import { spawnSync } from "node:child_process";
import { lstatSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, posix } from "node:path";
import { CliError, ExitCode } from "../util/errors.js";
import type { SourceFiles } from "./run/resolve.js";

/** What can be read here at all: sources, data models, SQL and manifests. */
const READABLE = /\.(?:[mc]?[jt]sx?|json|ya?ml|sql|html)$/;
const NEVER = /(?:^|\/)node_modules\//;
/** A file larger than this is data, not source. */
const LARGEST = 4_000_000;

interface Given {
  input?: string;
  env?: NodeJS.ProcessEnv;
}

/** What git prints; `undefined` when it says no. */
export function askGit(top: string, args: string[], given: Given = {}): Buffer | undefined {
  const { status, stdout } = spawnSync("git", args, { cwd: top, ...given, maxBuffer: 1 << 30 });
  return status === 0 ? stdout : undefined;
}

export function git(top: string, args: string[], given?: Given): Buffer {
  const printed = askGit(top, args, given);
  if (printed) return printed;
  throw new CliError(`git ${args[0]} failed in ${top}`, { code: ExitCode.FAILURE });
}

/** The paths that git printed, each once. */
export const namesIn = (...printed: Buffer[]): string[] => [
  ...new Set(printed.flatMap((names) => names.toString("utf8").split("\0").filter(Boolean)))
];

const isRead = (path: string): boolean => READABLE.test(path) && !NEVER.test(path);

/** Of some paths those of files that are read here. */
export const listed = (paths: readonly string[]): string[] => paths.filter(isRead).sort();

/**
 * This folder as git would commit it now on top of `from`, with the new files
 * `added`: the name of a tree. An index of its own takes them in, so nothing
 * that a person sees of git is another one afterwards.
 */
export function treeNow(top: string, from: string, added: readonly string[]): string {
  const folder = mkdtempSync(join(tmpdir(), "oxyc-index-"));
  const env = { ...process.env, GIT_INDEX_FILE: join(folder, "index") };
  const differ = (which: string): string[] =>
    namesIn(
      git(top, ["diff", "--name-only", "--no-renames", `--diff-filter=${which}`, "-z", from])
    );
  const isSource = (path: string): boolean => lstatSync(join(top, path)).size <= LARGEST;
  const take = (how: string, paths: readonly string[]): Buffer =>
    git(top, ["update-index", how, "--remove", "-z", "--stdin"], { env, input: paths.join("\0") });
  try {
    git(top, ["read-tree", from], { env });
    take("--force-remove", listed(differ("D")));
    take("--add", [...listed(differ("d")), ...listed(added).filter(isSource)]);
    return git(top, ["write-tree"], { env }).toString().trim();
  } finally {
    rmSync(folder, { recursive: true });
  }
}

interface Entry {
  path: string;
  blob: string;
  isLink: boolean;
}

function entriesOf(top: string, commit: string): Entry[] {
  const lines = git(top, ["ls-tree", "-r", "-l", "-z", commit]).toString("utf8").split("\0");
  return lines.flatMap((line) => {
    const [facts = "", path = ""] = line.split("\t");
    const [mode, type, blob = "", size] = facts.split(/\s+/);
    const wanted = type === "blob" && isRead(path) && Number(size) <= LARGEST;
    return wanted ? [{ path, blob, isLink: mode === "120000" }] : [];
  });
}

/** Reads many files of a commit in one go. */
function readBlobs(top: string, blobs: readonly string[], into: Map<string, string>): void {
  const out = git(top, ["cat-file", "--batch"], { input: `${blobs.join("\n")}\n` });
  let at = 0;
  for (const blob of blobs) {
    const line = out.indexOf(10, at);
    const size = Number(out.toString("utf8", at, line).split(" ")[2]);
    into.set(blob, out.toString("utf8", line + 1, line + 1 + size));
    at = line + 1 + size + 1;
  }
}

/** Everything of one kind is wanted together, so it is fetched together. */
const KINDS = [/\.[mc]?[jt]sx?$/, /\.ya?ml$/, /\.sql$/, /\.(?:json|html)$/];

/**
 * The files of a commit, or of a tree. Texts already read are kept in `texts` by
 * what they hold, so two commits that share a file read it once.
 */
export function filesAt(
  top: string,
  commit: string,
  texts = new Map<string, string>()
): SourceFiles {
  const entries = entriesOf(top, commit).sort((a, b) => (a.path < b.path ? -1 : 1));
  const blobs = new Map(entries.map(({ path, blob }) => [path, blob]));
  for (const { path, blob } of entries.filter(({ isLink }) => isLink)) {
    const to = git(top, ["cat-file", "blob", blob]).toString("utf8");
    blobs.set(path, blobs.get(posix.join(posix.dirname(path), to)) ?? blob);
  }
  const paths = [...blobs.keys()];
  const read = (path: string): string | undefined => {
    const blob = blobs.get(path);
    if (blob === undefined) return undefined;
    if (!texts.has(blob)) {
      const kind = KINDS.find((each) => each.test(path));
      const wanted = paths.filter((each) => kind?.test(each) ?? each === path);
      const all = new Set(wanted.flatMap((each) => blobs.get(each) ?? []));
      readBlobs(
        top,
        [...all].filter((each) => !texts.has(each)),
        texts
      );
    }
    return texts.get(blob);
  };
  return { has: (path) => blobs.has(path), paths: () => paths, read };
}
