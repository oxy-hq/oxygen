/**
 * An app's functions, bundled by the command publish gives esbuild, into a
 * folder of their own instead of the app's build.
 *
 * All in one go: each comes out the same as alone, and an app with eighty of
 * them starts in a second instead of half a minute. When one does not bundle,
 * esbuild writes none of them, as publish would, and says which file it is.
 */

import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { LocalApp } from "../local-app/app.js";
import { buildEnv } from "../local-app/build.js";
import { bundleFunctions } from "../publish/functions.js";
import type { Bundle } from "./own-functions-run.js";

/** Runs a command in the app's folder; rejects with what it said when it fails. */
export type Command = (command: string, args: string[], app: LocalApp) => Promise<void>;

export interface Entry {
  name: string;
  /** Its source, from the app's folder. */
  entry: string;
}

export interface Bundled {
  bundles: Map<string, Bundle>;
  /** Why there are none. */
  failed?: string;
  /** Remove the folder. */
  close(): void;
}

export const spawned: Command = (command, args, app) =>
  new Promise((done, failed) => {
    // pnpm would install the packages of a folder that has none: this only looks.
    const env = { ...buildEnv(app), pnpm_config_verify_deps_before_run: "false" };
    const child = spawn(command, args, { cwd: app.dir, env, stdio: ["ignore", "ignore", "pipe"] });
    let said = "";
    child.stderr.on("data", (chunk) => {
      said += chunk;
    });
    child.once("error", failed);
    child.once("close", (code) => {
      if (code === 0) done();
      else failed(new Error(said.trim() || `${command} ended with ${code}`));
    });
  });

/** What esbuild complained about, and where, without the source it shows; or why it never ran. */
function complaint(cause: unknown): string {
  const said = String((cause as Error).message);
  const [, error] = said.match(/\[ERROR\]\s*(.*)/) ?? [];
  const [, place] = said.match(/^\s+(\S+:\d+):\d+:$/m) ?? [];
  if (error) return place ? `${error} (${place})` : error;
  return said.match(/^[\s×]*(.*(?:not found|ENOENT).*)$/m)?.[1] ?? said;
}

/** The command publish runs for one function, for all of `entries` at once. */
function commandFor(entries: Entry[], app: LocalApp, into: string): [string, string[]] {
  let command = "";
  let words: string[] = [];
  bundleFunctions(entries.slice(0, 1), app.dir, into, (_label, name, args) => {
    command = name;
    words = args.flatMap((word) => {
      if (word.startsWith("--outfile=")) return [`--outdir=${join(into, "functions")}`];
      return word === entries[0]?.entry ? entries.map((one) => `${one.name}=${one.entry}`) : [word];
    });
  });
  return [command, words];
}

/** Bundle `entries` of `app`. */
export async function bundled(
  entries: Entry[],
  app: LocalApp,
  run: Command = spawned
): Promise<Bundled> {
  const into = realpathSync(mkdtempSync(join(tmpdir(), "oxyc-functions-")));
  const close = (): void => {
    process.off("exit", close);
    rmSync(into, { recursive: true, force: true });
  };
  // Whoever stops it while it bundles would leave the folder behind.
  process.once("exit", close);
  const bundles = new Map<string, Bundle>();
  if (!entries.length) return { bundles, close };
  try {
    await run(...commandFor(entries, app, into), app);
  } catch (cause) {
    return { bundles, failed: complaint(cause), close };
  }
  const folder = join(into, "functions");
  for (const { name } of entries) {
    bundles.set(name, { folder, code: readFileSync(join(folder, `${name}.js`), "utf8") });
  }
  return { bundles, close };
}
