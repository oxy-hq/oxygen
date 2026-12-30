/** A git repository in a folder of its own, for tests. */

import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, realpathSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import type { SourceFiles } from "./run/resolve.js";

/** `origin/main` is where the test puts it. */
export class OwnRepository {
  readonly top: string;

  constructor(folder = mkdtempSync(join(tmpdir(), "own-repository-"))) {
    this.top = realpathSync(folder);
    this.git("init", "-q", "-b", "main");
    this.git("config", "user.name", "a");
    this.git("config", "user.email", "a@example.com");
    this.git("config", "commit.gpgsign", "false");
  }

  git(...args: string[]): string {
    return execFileSync("git", args, { cwd: this.top, encoding: "utf8" }).trim();
  }

  write(texts: Record<string, string>): this {
    for (const [path, text] of Object.entries(texts)) {
      mkdirSync(dirname(join(this.top, path)), { recursive: true });
      writeFileSync(join(this.top, path), text);
    }
    return this;
  }

  commit(texts: Record<string, string> = {}): string {
    this.write(texts).git("add", "-A");
    this.git("commit", "-q", "-m", "a change");
    return this.git("rev-parse", "HEAD");
  }

  /** What is here is live now. */
  release(): this {
    this.git("update-ref", "refs/remotes/origin/main", "HEAD");
    return this;
  }
}

/** All its files, by path. */
export const textsOf = (files: SourceFiles): Record<string, string | undefined> =>
  Object.fromEntries(files.paths().map((path) => [path, files.read(path)]));
