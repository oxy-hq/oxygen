/**
 * The two versions of an app that are compared: which commits a person means,
 * and the built pages of each.
 *
 * A version at a commit is built once, in `oxyc`'s own cache, from what git
 * holds. The person's checkout is only read.
 */

import {
  cpSync,
  mkdtempSync,
  readdirSync,
  realpathSync,
  renameSync,
  rmSync,
  statSync,
  writeFileSync
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { LocalApp } from "../local-app/app.js";
import { buildAt, buildHere, commitOf, isRunning, keptAs } from "../local-app/build.js";
import { askGit } from "../model-check/repository.js";
import { usageError } from "../util/errors.js";
import { repoRoot } from "../util/git.js";
import { ensureDir, oxycCacheDir, slugifyForPath } from "../util/paths.js";

export interface Version {
  /** As a person would say it: `origin/main (fed9325)`, `what is in this folder`. */
  name: string;
  /** `null` for the folder as it is now. */
  commit: string | null;
}

export interface VersionPair {
  before: Version & { commit: string };
  after: Version;
}

/** What the branch of the checkout is compared with when nobody names a version. */
const MAIN = ["origin/main", "origin/master", "main", "master"];

/** `fed9325` for a name that is the commit itself, else the name with the commit after it. */
function named(ref: string, commit: string): VersionPair["before"] {
  const short = commit.slice(0, 7);
  return { name: commit.startsWith(ref) ? short : `${ref} (${short})`, commit };
}

/** Where the checked-out branch left the main one. */
function whereItLeft(dir: string): VersionPair["before"] {
  if (!repoRoot(dir)) {
    throw usageError(`${dir} is not in a git repository, so it has no earlier version`);
  }
  for (const main of MAIN) {
    const found = askGit(dir, ["merge-base", "HEAD", main]);
    if (found) return named(main, found.toString().trim());
  }
  throw usageError(
    `${dir} has no branch ${MAIN[0]} to compare with`,
    "name the version to compare with: oxyc compare <commit>"
  );
}

/** Which two versions of the app in `dir` are meant. */
export function versionsOf(dir: string, old?: string, now?: string): VersionPair {
  const at = (ref: string) => named(ref, commitOf(dir, ref));
  const before = old === undefined ? whereItLeft(dir) : at(old);
  const after = now === undefined ? { name: "what is in this folder", commit: null } : at(now);
  for (const { name, commit } of [before, after]) {
    if (commit === null) continue;
    // Said at once, and not after the other version is built.
    if (askGit(dir, ["cat-file", "-e", `${commit}:./oxy-app.json`])) continue;
    throw usageError(
      `this app is not in ${name}, so there is nothing to compare with`,
      "name a version that has it: oxyc compare <commit>"
    );
  }
  return { before, after };
}

/** What this command keeps about one repository: its old versions, and the reports. */
export const compareDir = (dir: string): string =>
  join(oxycCacheDir(), "compare", slugifyForPath(repoRoot(dir) ?? dir));

/** An unpacked repository with its packages can take a gigabyte, and an old one is seldom asked for again. */
const KEPT = 3;
/** Before the number of each run that reads the pages of a version. A new one makes it the version used last. */
const READ_BY = ".oxyc-read-by-";

/** The app with a copy of its pages for this run: the next build in its folder, as `oxyc demo` begins with one, empties that. */
function copied(app: LocalApp): LocalApp {
  const built = mkdtempSync(join(tmpdir(), "oxyc-compare-"));
  process.once("exit", () => rmSync(built, { recursive: true, force: true }));
  cpSync(realpathSync(app.built), built, { recursive: true });
  return { ...app, built };
}

/** The app with the pages of one version, built now or before. */
export function builtVersion(dir: string, { commit }: Version): LocalApp {
  if (commit === null) return copied(buildHere(dir));
  const folder = join(compareDir(dir), "versions");
  // For nobody else: the settings it is built with may hold a secret.
  const version = ensureDir(join(folder, keptAs(dir, commit)), 0o700);
  writeFileSync(join(version, READ_BY + process.pid), "");
  const app = buildAt(dir, commit, version);
  const lastUsed = (path: string) => statSync(path, { throwIfNoEntry: false })?.mtimeMs ?? 0;
  const versions = readdirSync(folder).map((name) => join(folder, name));
  for (const old of versions.sort((a, b) => lastUsed(b) - lastUsed(a)).slice(KEPT)) {
    try {
      if (readdirSync(old).some((name) => isRunning(Number(name.split(READ_BY)[1])))) continue;
      // Out of the way at once: to remove it takes seconds, and another run may ask for it.
      renameSync(old, `${old}-${process.pid}`);
      rmSync(`${old}-${process.pid}`, { recursive: true, force: true });
    } catch {
      // Another run removes it at this very moment.
    }
  }
  return app;
}
