/**
 * Where the source of a live app is: which repository, which folder.
 *
 * FROM THE LIVE BUILD, not from the app's registration. `source_repo` on an app
 * row is the default it was created with; the one on a build is what `oxyc
 * publish` read from git. The folder is then the one whose `oxy-app.json` names
 * the app.
 */

import { readFileSync } from "node:fs";
import { join, relative } from "node:path";
import {
  type AppIdentity,
  appLabel,
  type BuildHistory,
  liveBuild
} from "../commands/apps-client.js";
import { appManifests, COMMIT_RE, repoSlugOf } from "../commands/apps-drift.js";
import { SDK_PACKAGE } from "../publish/versions.js";
import { reaches, sdkSpec } from "./bump.js";
import { installRoot } from "./workcopy.js";

/** Why an app was left alone. None of these is a failure of the upgrade. */
export type SkipReason =
  | "not_published"
  | "source_unrecorded"
  | "asked_to_skip"
  | "app_dir_not_found"
  | "app_dir_ambiguous"
  | "no_sdk"
  | "sdk_declared_elsewhere"
  | "already_there";

export interface Skip {
  app: string;
  reason: SkipReason;
  detail: string;
}

/** A live app and what its build says it was made from. */
export interface Source {
  app: AppIdentity;
  /** `<owner>/<name>`. */
  repo: string;
  sha: string;
}

export interface Place {
  /** Every app published from this folder: a customer and its staging org often share one. */
  apps: string[];
  repo: string;
  /** Relative to the repository root. */
  dir: string;
  /** The live commits, to say what else would ship with the upgrade. */
  shas: string[];
  /** The SDK it has: the version its lockfile holds, or else what `package.json` says. */
  from: string;
  /** What `package.json` says: `^2.36.0`. */
  range: string;
}

type Committed = (path: string) => string | undefined;

export function sourceOf(app: AppIdentity, history: BuildHistory): Source | Skip {
  const label = appLabel(app);
  const build = liveBuild(history);
  if (!build) return { app: label, reason: "not_published", detail: "nothing is live" };
  const repo = build.source_repo ? repoSlugOf(build.source_repo) : undefined;
  const sha = build.commit_sha ?? "";
  if (!repo || !COMMIT_RE.test(sha)) {
    return {
      app: label,
      reason: "source_unrecorded",
      detail: `live build ${build.build_id} does not say which repository and commit it came from`
    };
  }
  return { app, repo, sha };
}

/**
 * The folder for one app.
 *
 * Exact identity first. Otherwise the ONE folder with the app's slug: a staging
 * org is published from the customer's folder with `--org`, so no manifest names
 * it. Two such folders are not guessed between.
 */
function folderOf(app: AppIdentity, manifests: ReturnType<typeof appManifests>): string | Skip {
  const sameSlug = manifests.filter((m) => m.slug === app.slug);
  const exact = sameSlug.filter((m) => m.orgSlug === app.org_slug);
  const candidates = exact.length > 0 ? exact : sameSlug;
  const [found] = candidates;
  const label = appLabel(app);
  if (!found) {
    return {
      app: label,
      reason: "app_dir_not_found",
      detail: `no oxy-app.json on the default branch has slug "${app.slug}"`
    };
  }
  if (candidates.length > 1) {
    return {
      app: label,
      reason: "app_dir_ambiguous",
      detail: `${candidates.map((m) => m.dir).join(" and ")} both have slug "${app.slug}"`
    };
  }
  return found.dir;
}

/**
 * The SDK the committed lockfile holds for the app in `dir`. `^2.31.0` can have
 * been 2.37.0 for months: moving that app to 2.36.0 is a step back. A lockfile
 * that answers for another range than `package.json` has now is not what gets
 * installed, and is not believed.
 */
function lockedSdk(root: string, dir: string, range: string, committed: Committed) {
  const at = installRoot(root, dir);
  const lock = committed(join(at, "pnpm-lock.yaml"));
  if (lock !== undefined) {
    // pnpm 12 writes a document about itself first, and that has a folder `.` too.
    const [, ...importers] = lock.split(`\n  ${relative(at, dir) || "."}:\n`);
    const own = importers.map((text) => text.split(/\n {0,2}\S/)[0]).join("\n");
    const entry = new RegExp(`'${SDK_PACKAGE}':\\s+specifier: (\\S+)\\s+version: ([^\\s(]+)`);
    const [, specifier, version] = entry.exec(own) ?? [];
    return specifier?.replaceAll("'", "") === range ? version : undefined;
  }
  return npmLockedSdk(committed(join(dir, "package-lock.json")), range);
}

function npmLockedSdk(lock: string | undefined, range: string): string | undefined {
  try {
    const { packages } = JSON.parse(lock ?? "{}");
    const { dependencies, devDependencies } = packages[""];
    const asked = dependencies?.[SDK_PACKAGE] ?? devDependencies?.[SDK_PACKAGE];
    return asked === range ? packages[`node_modules/${SDK_PACKAGE}`]?.version : undefined;
  } catch {
    return undefined;
  }
}

/** What the committed `package.json` says, or why there is nothing to move. */
function currentSpec(label: string, packageJson: string): string | Skip {
  const spec = sdkSpec(packageJson);
  if (spec.kind === "none") {
    return { app: label, reason: "no_sdk", detail: "does not use @oxy-hq/sdk" };
  }
  if (spec.kind === "unmovable") {
    return {
      app: label,
      reason: "sdk_declared_elsewhere",
      detail: `package.json says "${spec.spec}", so the version is set somewhere else`
    };
  }
  return spec.spec;
}

/**
 * The folders to upgrade in one clone.
 *
 * `committed` reads a file as it is at the default branch, not as it is on
 * disk: on a second run the working copy already has the new version, and
 * would read as "already there".
 */
export function placesIn(
  root: string,
  sources: Source[],
  version: string,
  committed: Committed
): { places: Place[]; skips: Skip[] } {
  const manifests = appManifests(root);
  const places = new Map<string, Place>();
  const skips: Skip[] = [];
  for (const { app, repo, sha } of sources) {
    const dir = folderOf(app, manifests);
    if (typeof dir !== "string") {
      skips.push(dir);
      continue;
    }
    const known = places.get(dir);
    if (known) {
      known.apps.push(appLabel(app));
      if (!known.shas.includes(sha)) known.shas.push(sha);
      continue;
    }
    const label = appLabel(app);
    const range = currentSpec(label, committed(join(dir, "package.json")) ?? "");
    if (typeof range !== "string") {
      skips.push(range);
      continue;
    }
    const from = lockedSdk(root, dir, range, committed) ?? range;
    if (reaches(from, version)) {
      skips.push({ app: label, reason: "already_there", detail: `already on ${from}` });
      continue;
    }
    places.set(dir, { apps: [label], repo, dir, shas: [sha], from, range });
  }
  return { places: [...places.values()], skips };
}

/** None in a file that is no JSON: its install fails and says so, and the other apps go on. */
export function readScripts(appDir: string): Record<string, string> {
  try {
    const parsed = JSON.parse(readFileSync(join(appDir, "package.json"), "utf8"));
    return (parsed as { scripts?: Record<string, string> }).scripts ?? {};
  } catch {
    return {};
  }
}
