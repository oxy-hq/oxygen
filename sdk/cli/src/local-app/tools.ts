/**
 * Packages too big to ship inside `oxyc`, found or fetched when a command needs
 * them.
 *
 * A database that runs a data model's SQL is 114 MB, and every other verb would
 * pay for it. So these are not dependencies of `@oxy-hq/cli`: the first command
 * that needs one says so, gets that exact version from the npm registry into
 * `oxyc`'s own cache, and every later run finds it there. Nothing is installed
 * into the project the command runs in.
 *
 * In this repository they are dev dependencies at the same versions
 * (`tools.test.ts` holds the two together), so the tests run them for real.
 */

import { spawnSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { pathToFileURL } from "node:url";
import * as log from "../ui/log.js";
import { CliError, ExitCode } from "../util/errors.js";
import { ensureDir, oxycCacheDir, slugifyForPath } from "../util/paths.js";

export interface Tool {
  /** The npm package. */
  name: string;
  version: string;
  /** The file of it that an `import` loads. */
  entry: string;
  /** What it is, for the line that says it is being fetched. */
  what: string;
  size: string;
  /** Its part for this machine, a package of its own. */
  native?: string;
}

/** Runs SQL: the made-up rows live in it. */
export const DUCKDB: Tool = {
  name: "@duckdb/node-api",
  version: "1.5.6-r.2",
  entry: "lib/index.js",
  what: "DuckDB",
  size: "114 MB",
  native: `@duckdb/node-bindings-${process.platform}-${process.arch}`
};

/** The platform's own data model engine, as it is on npm: a few weeks older than the one a deployment runs. */
export const AIRLAYER: Tool = {
  name: "airlayer",
  version: "0.4.0",
  entry: "airlayer.js",
  what: "the data model engine",
  size: "2 MB"
};

/** Postgres in memory, for an app's own tables. */
export const PGLITE: Tool = {
  name: "@electric-sql/pglite",
  version: "0.5.8",
  entry: "dist/index.js",
  what: "Postgres in memory",
  size: "25 MB"
};

/** Drives a browser. The browser itself is the machine's. */
export const PLAYWRIGHT: Tool = {
  name: "playwright-core",
  version: "1.66.1",
  entry: "index.mjs",
  what: "the browser driver",
  size: "14 MB"
};

export const TOOLS: readonly Tool[] = [DUCKDB, AIRLAYER, PGLITE, PLAYWRIGHT];

/** Named after its part for this machine: a cache may serve two kinds, or hold one without the part. */
const folderOf = ({ name, version, native = name }: Tool): string =>
  join(oxycCacheDir(), "tools", slugifyForPath(`${native}@${version}`));

/** Where that version is installed beside this `oxyc` or above it; `undefined` when it is not. */
function installed({ name, version }: Tool): string | undefined {
  const { resolve } = createRequire(import.meta.url);
  return resolve
    .paths(name)
    ?.map((folder) => join(folder, name))
    .find((folder) => {
      const manifest = join(folder, "package.json");
      return existsSync(manifest) && JSON.parse(readFileSync(manifest, "utf8")).version === version;
    });
}

/** What npm says when this machine is in the way. All else is the network, or the registry. */
const ON_THIS_DISK = /\b(ENOSPC|EACCES|EPERM|EROFS)\b/;

/** Whether the part for this machine came too: npm calls it optional, and says nothing when it did not. */
const isWhole = (folder: string, { native }: Tool): boolean =>
  !native || ["", "-musl"].some((libc) => existsSync(join(folder, "node_modules", native + libc)));

/**
 * Under a name of its own until it is whole: an interrupted install must not be
 * found next time, and another `oxyc` may be fetching the same at this moment.
 */
function fetchTool(tool: Tool, folder: string): void {
  log.info(`getting ${tool.what} (${tool.size}), once: ${tool.name} ${tool.version}`);
  ensureDir(dirname(folder));
  const partial = mkdtempSync(`${folder}.partial-`);
  writeFileSync(join(partial, "package.json"), '{"private":true}\n');
  const args = ["--ignore-scripts", "--no-audit", "--no-fund", "--loglevel=error"];
  const what = ["--include=optional", `${tool.name}@${tool.version}`];
  const got = spawnSync("npm", ["install", ...args, ...what], {
    cwd: partial,
    encoding: "utf8",
    stdio: ["ignore", "ignore", "pipe"]
  });
  if (got.error || got.status !== 0 || !isWhole(partial, tool)) {
    rmSync(partial, { recursive: true, force: true });
    const said = (got.error?.message ?? got.stderr ?? "").trim() || `npm left out ${tool.native}`;
    const isHere = got.error !== undefined || ON_THIS_DISK.test(said);
    throw new CliError(`could not get ${tool.what} (${tool.name} ${tool.version}) from npm`, {
      code: isHere ? ExitCode.FAILURE : ExitCode.UNAVAILABLE,
      detail: said.split("\n").slice(0, 3).join("\n"),
      hint: got.error && "install Node, which npm comes with (nodejs.org, or brew install node)"
    });
  }
  try {
    renameSync(partial, folder);
  } catch (cause) {
    rmSync(partial, { recursive: true, force: true });
    // The other one was faster.
    if (!existsSync(folder)) throw cause;
  }
}

/** A file of the package, from this install of `oxyc` or from its cache, fetched when in neither. */
export function toolFile(tool: Tool, file: string): string {
  const here = installed(tool);
  if (here) return join(here, file);
  const folder = folderOf(tool);
  if (!existsSync(folder)) fetchTool(tool, folder);
  return join(folder, "node_modules", tool.name, file);
}

/** Its module. By its path: the standalone `oxyc` finds no package on the disk by its name. */
export const loadTool = async <T>(tool: Tool): Promise<T> =>
  (await import(pathToFileURL(toolFile(tool, tool.entry)).href)) as T;
