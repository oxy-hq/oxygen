/**
 * The custom app a command is run in: its manifest, its built pages, and the
 * workspace whose data model it reads.
 */

import { existsSync, readdirSync, realpathSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { buildSteps, loadPublishManifest, type PublishManifest } from "../publish/manifest.js";
import { CliError, ExitCode, usageError } from "../util/errors.js";
import { repoRoot } from "../util/git.js";

export interface LocalApp {
  /** The folder with `oxy-app.json`. */
  dir: string;
  orgSlug: string;
  slug: string;
  name: string;
  manifest: PublishManifest;
  /** Where the platform serves it, and where its build expects to be. */
  basePath: string;
  /** The folder its build writes to. */
  built: string;
  /** The folder with the data model it reads; `undefined` when none is near. */
  workspace?: string;
}

const isWorkspace = (dir: string): boolean =>
  existsSync(join(dir, "config.yml")) && existsSync(join(dir, "semantics"));

const foldersIn = (dir: string): string[] =>
  readdirSync(dir, { withFileTypes: true })
    .filter((entry) => entry.isDirectory() && !entry.name.startsWith("."))
    .map((entry) => join(dir, entry.name));

/**
 * The nearest workspace to an app of the project in `top`: a folder above the
 * app, or beside one of those. An app's repository is the workspace itself, or
 * keeps it in a folder of its own.
 */
export function workspaceNear(dir: string, top = repoRoot(dir)): string | undefined {
  const last = top && realpathSync(top);
  for (let at = realpathSync(dir); ; at = dirname(at)) {
    if (isWorkspace(at)) return at;
    // Outside a repository, what is beside a folder may be another project's.
    const beside = last ? foldersIn(at).find(isWorkspace) : undefined;
    if (beside) return beside;
    if (at === last || dirname(at) === at) return undefined;
  }
}

/**
 * The app in `dir`, whose project is in `top` (its repository when absent).
 * Throws when there is none, or it does not say who it is.
 */
export function localApp(dir: string, top?: string): LocalApp {
  const manifest = loadPublishManifest(dir);
  if (!manifest) {
    throw usageError(
      `no oxy-app.json in ${dir}`,
      "run this in a custom app's folder, or name one with --app-dir <folder>"
    );
  }
  const { orgSlug, slug } = manifest;
  if (!orgSlug || !slug) {
    throw new CliError(`${join(dir, "oxy-app.json")} needs both \`slug\` and \`orgSlug\``, {
      code: ExitCode.USAGE,
      hint: "the address its pages are built for is made of the two"
    });
  }
  return {
    dir: resolve(dir),
    orgSlug,
    slug,
    name: manifest.name || slug,
    manifest,
    basePath: `/customer-apps/${orgSlug}/${slug}/`,
    built: join(resolve(dir), buildSteps(manifest).outDir),
    workspace: workspaceNear(dir, top)
  };
}
