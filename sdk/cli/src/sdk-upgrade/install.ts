/**
 * Which SDK an app is checked with, and the proof that it is that one.
 *
 * `^2.36.0` is not a version. pnpm keeps what a lockfile holds and otherwise
 * takes the newest 2.x on the registry, so both sides are held to one: the
 * upgraded code to the version asked for, the unchanged code to the one it had.
 */

import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { SDK_PACKAGE, sdkVersion } from "../publish/versions.js";
import { bump, operatorOf, reaches } from "./bump.js";
import type { StepRun } from "./exec.js";
import type { Place } from "./places.js";
import { logPath, type Work } from "./work.js";
import { installRoot } from "./workcopy.js";

const INSTALL = "pnpm install --no-frozen-lockfile";

export type Installed = (place: Place) => StepRun;

/** The SDK in `node_modules`; `sdkVersion` alone answers from `package.json` when there is none. */
export const installedSdk = (appDir: string): string | undefined =>
  existsSync(join(appDir, "node_modules", SDK_PACKAGE)) ? sdkVersion(appDir) : undefined;

/** One install per workspace the places are in. */
async function install(
  work: Work,
  root: string,
  places: Place[],
  name: string
): Promise<Installed> {
  const runs = new Map<string, StepRun>();
  for (const place of places) {
    const dir = installRoot(root, place.dir);
    if (runs.has(dir)) continue;
    runs.set(dir, await work.run(INSTALL, join(root, dir), logPath(work, { ...place, dir }, name)));
  }
  return (place) => runs.get(installRoot(root, place.dir)) as StepRun;
}

/**
 * Put exactly one version in every place, with its range operator back at the end.
 *
 * TWO INSTALLS. `^2.38.0` in a lockfile that holds 2.36.0 resolves to the
 * newest 2.x on the registry, so asking for 2.38.0 would test whatever came out
 * since, and the same command would mean something else tomorrow. The exact
 * version goes into the lockfile first; the range then keeps what is locked.
 */
async function installExactly(
  work: Work,
  root: string,
  places: Place[],
  versionOf: (place: Place) => string,
  name: string
): Promise<Installed> {
  const files = places.map((place) => {
    const path = join(root, place.dir, "package.json");
    const operator = operatorOf(place.range);
    return { path, original: readFileSync(path, "utf8"), version: versionOf(place), operator };
  });
  const write = (exact: boolean) => {
    for (const { path, original, version, operator } of files) {
      writeFileSync(path, bump(original, version, { exact, operator }));
    }
  };
  write(true);
  const pinned = await install(work, root, places, name);
  write(false);
  const ranged = await install(work, root, places, `${name}-range`);
  return (place) => {
    const [first, second] = [pinned(place), ranged(place)];
    return first.ok ? { ...second, seconds: first.seconds + second.seconds } : first;
  };
}

/** The upgraded code, with the version asked for. */
export const installUpgrade = (work: Work, root: string, places: Place[]): Promise<Installed> =>
  installExactly(work, root, places, () => work.version, "install");

/**
 * The unchanged code, with the SDK it had. `undefined` for a place where that
 * SDK could not be installed: nothing can be said about it without the upgrade.
 *
 * As it is first, so a lockfile has its say. An app that has none, or npm's,
 * gets the newest SDK that way, which is the upgrade itself: what the upgrade
 * broke then fails "without" it too, and reads as an old failure. Such an app is
 * held to the version it is upgraded from.
 */
export async function installUnchanged(
  work: Work,
  before: string,
  places: Place[]
): Promise<(place: Place) => StepRun | undefined> {
  const asIs = await install(work, before, places, "before-install");
  const isUpgraded = (place: Place): boolean => {
    const landed = installedSdk(join(before, place.dir));
    return landed !== undefined && reaches(landed, work.version);
  };
  const drifted = places.filter((place) => asIs(place).ok && isUpgraded(place));
  if (drifted.length === 0) return asIs;
  const had = (place: Place): string => place.from.slice(operatorOf(place.from).length);
  const held = await installExactly(work, before, drifted, had, "before-install-held");
  return (place) => {
    if (!drifted.includes(place)) return asIs(place);
    return held(place).ok && !isUpgraded(place) ? held(place) : undefined;
  };
}
