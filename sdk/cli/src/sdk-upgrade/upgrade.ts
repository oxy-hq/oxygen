/**
 * Bump, install, check, and say whether a failure is the upgrade's.
 *
 * A step that fails is run again on the unchanged code. If it fails there too,
 * the upgrade did not break it. Without that second run every app with an old
 * failing test reads as broken by the SDK.
 *
 * An app that builds is then opened, beside its unchanged build
 * (`open-app.ts`): a test suite does not notice a page that comes up blank.
 */

import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { messageOf } from "../checks/outcome.js";
import { bundlingCommand } from "../publish/functions.js";
import {
  buildSteps,
  declaredFunctions,
  functionEntry,
  type PublishManifest
} from "../publish/manifest.js";
import { newErrors, quote, type StepRun, tellingLines } from "./exec.js";
import { installedSdk, installUnchanged, installUpgrade } from "./install.js";
import { type Opener, openApp, type ScreensReport } from "./open-app.js";
import { sharedPackages } from "./packages.js";
import { type Place, readScripts } from "./places.js";
import { basePathOf } from "./serve-build.js";
import { beforeDir, cloneDir, folderOf, logPath, type Work } from "./work.js";
import { ensureBefore, unreleasedFiles } from "./workcopy.js";

export type StepName = "install" | "typecheck" | "test" | "build" | "functions" | "open";

export type UpgradeStatus =
  /** Every step passed. */
  | "ready"
  /** Every step passed, and the app has no test script: the least a "ready" can mean. */
  | "ready_untested"
  /** A step fails with the new SDK and passes without it. */
  | "broken_by_upgrade"
  /** A step fails with the new SDK and without it. */
  | "failing_before"
  /** A step fails, and whether the upgrade did it is not known: any failed install is one. */
  | "failed";

export interface StepReport extends StepRun {
  step: StepName;
  /** The same step on the unchanged code; only for a step that failed. */
  before?: "passes" | "fails" | "not_run";
  why?: string[];
  /** Errors that are not in the run without the upgrade, of a step that fails there too. */
  new_errors?: string[];
  /** What it said when it failed, of a step that passed when it was run again. */
  failed_once?: string[];
}

export interface OtherSdk {
  dir: string;
  version: string;
}

export interface UpgradeReport {
  apps: string[];
  repo: string;
  dir: string;
  from: string;
  to: string;
  status: UpgradeStatus;
  steps: StepReport[];
  /** What the app's screens showed; null when it was not opened. */
  screens: ScreensReport | null;
  /**
   * Packages of the repository that ship inside the app and keep an SDK of their
   * own. The app's `package.json` does not move it, so it may ship both.
   */
  other_sdks: OtherSdk[];
  /** Files on the default branch that are not live yet, the app's and its packages'; they would ship too. */
  unreleased_files: number | null;
  path: string;
}

/**
 * The manifest is read, not validated. An invalid one is publish's to refuse;
 * throwing over one app here would end the run for all the others.
 */
function manifestOf(appDir: string): PublishManifest | undefined {
  try {
    return JSON.parse(readFileSync(join(appDir, "oxy-app.json"), "utf8")) as PublishManifest;
  } catch {
    return undefined;
  }
}

/** The app a folder is built and opened as. One published to several orgs is the same code. */
const servedAs = (place: Place): string => place.apps[0] ?? "";

/** The build `oxyc publish` runs, for the address it sets, so one that passes here is the one it ships. */
function buildCommand(appDir: string, place: Place): string {
  const { command } = buildSteps(manifestOf(appDir));
  return `export OXY_APP_BASE_PATH='${basePathOf(servedAs(place))}'; ${command}`;
}

/**
 * What publish does after the build: the app's functions, which import the SDK
 * too. Neither the build nor, in many apps, the typecheck reads them.
 */
function functionsCommand(appDir: string): string | undefined {
  const manifest = manifestOf(appDir);
  const entries = declaredFunctions(manifest).map((name) => ({
    name,
    entry: functionEntry(manifest, name)
  }));
  if (entries.length === 0) return undefined;
  return ["pnpm", ...bundlingCommand(entries, buildSteps(manifest).outDir).map(quote)].join(" ");
}

/** The app's own steps, in the order a person would run them. */
function stepsOf(root: string, place: Place): Array<[StepName, string]> {
  const appDir = join(root, place.dir);
  const scripts = readScripts(appDir);
  const steps: Array<[StepName, string]> = [];
  if (scripts.typecheck) steps.push(["typecheck", "pnpm run typecheck"]);
  if (scripts.test) steps.push(["test", "pnpm run test"]);
  steps.push(["build", buildCommand(appDir, place)]);
  const functions = functionsCommand(appDir);
  if (functions) steps.push(["functions", functions]);
  return steps;
}

/** `pnpm install` can succeed and leave the old SDK in place; that is not an upgrade. */
function installReport(run: StepRun, appDir: string, version: string): StepReport {
  if (!run.ok) return { step: "install", ...run, why: tellingLines(run) };
  const landed = installedSdk(appDir);
  if (landed === version) return { step: "install", ...run };
  return {
    step: "install",
    ...run,
    ok: false,
    why: [`installed @oxy-hq/sdk ${landed ?? "(nothing)"}, not ${version}`]
  };
}

async function check(work: Work, place: Place, root: string): Promise<StepReport[]> {
  const reports: StepReport[] = [];
  for (const [step, command] of stepsOf(root, place)) {
    const run = await work.run(command, join(root, place.dir), logPath(work, place, step));
    reports.push({ step, ...run, ...(!run.ok && { why: tellingLines(run) }) });
  }
  return reports;
}

/**
 * One failure is not yet the upgrade's: a test with a time limit fails on a busy
 * machine too. Before it is called broken, the step has to fail a second time.
 */
async function tryAgain(work: Work, place: Place, report: StepReport): Promise<void> {
  const root = cloneDir(work.dir, place.repo);
  const command = new Map(stepsOf(root, place)).get(report.step);
  if (!command) return;
  const log = logPath(work, place, `${report.step}-again`);
  const run = await work.run(command, join(root, place.dir), log);
  if (!run.ok) return;
  Object.assign(report, run, { failed_once: report.why });
  delete report.before;
  delete report.why;
  delete report.timedOut;
}

/** Run a failed step on the unchanged code and note how it went. */
async function compareStep(
  work: Work,
  place: Place,
  report: StepReport,
  before: string,
  command: string
): Promise<void> {
  const log = logPath(work, place, `before-${report.step}`);
  const run = await work.run(command, join(before, place.dir), log);
  report.before = run.ok ? "passes" : "fails";
  if (run.ok) return tryAgain(work, place, report);
  // An old failure hides a new one: the step fails either way.
  const added = newErrors(report, run, [cloneDir(work.dir, place.repo), before]);
  if (added.length > 0) report.new_errors = added;
}

/** Hold each failed step against the unchanged code, where that installs. */
async function compareWithBefore(
  work: Work,
  place: Place,
  before: string,
  installed: StepRun | undefined,
  steps: StepReport[]
): Promise<void> {
  const commands = new Map(stepsOf(before, place));
  const landed = installedSdk(join(before, place.dir));
  for (const report of steps.filter((s) => !s.ok)) {
    const command = commands.get(report.step);
    if (installed && report.step === "install") {
      report.before = installed.ok && landed ? "passes" : "fails";
    } else if (installed?.ok && command) {
      await compareStep(work, place, report, before, command);
    } else {
      report.before = "not_run";
    }
  }
}

/** Build the unchanged code; `undefined` when it does not build. */
async function buildBefore(
  work: Work,
  place: Place,
  before: string,
  installed: StepRun | undefined
): Promise<string | undefined> {
  const appDir = join(before, place.dir);
  if (!installed?.ok) return undefined;
  const log = logPath(work, place, "before-build");
  const built = await work.run(buildCommand(appDir, place), appDir, log);
  return built.ok ? outDirOf(appDir) : undefined;
}

const outDirOf = (appDir: string): string => join(appDir, buildSteps(manifestOf(appDir)).outDir);

/** Open the app as it was and as it is. A browser that fails is this app's failure, not the run's. */
async function open(
  work: Work,
  { place, steps }: Checked,
  opener: Opener,
  before: string | undefined
): Promise<ScreensReport | null> {
  const appDir = join(cloneDir(work.dir, place.repo), place.dir);
  const log = logPath(work, place, "open");
  const started = Date.now();
  const report = (problems: string[], known: StepReport["before"], first: string[] = []): void => {
    const seconds = Math.round((Date.now() - started) / 1000);
    const failed = { before: known, why: problems.slice(0, 5) };
    const once = first.length > 0 && problems.length === 0;
    steps.push({
      step: "open",
      ok: problems.length === 0,
      seconds,
      log,
      ...(problems[0] && failed),
      ...(once && { failed_once: first.slice(0, 5) })
    });
  };
  try {
    const look = () =>
      openApp({
        app: servedAs(place),
        now: outDirOf(appDir),
        before,
        declared: manifestOf(appDir)?.checks?.screens,
        pictures: join(work.dir, "screens", folderOf(place)),
        log,
        opener
      });
    const first = await look();
    // Looked at twice before it is called broken, like any other step.
    const { problems, screens } = first.problems.length > 0 ? await look() : first;
    report(problems, screens.compared ? "passes" : "not_run", first.problems);
    return screens;
  } catch (cause) {
    writeFileSync(log, `${messageOf(cause)}\n`);
    report([messageOf(cause)], "not_run");
    return null;
  }
}

export function verdict(steps: StepReport[]): UpgradeStatus {
  const failed = steps.filter((s) => !s.ok);
  if (failed.length === 0) {
    return steps.some((s) => s.step === "test") ? "ready" : "ready_untested";
  }
  // Nothing of the app was checked. Why a version does not install is as easily this
  // machine's, its network's or a rule of the repository's (a release age, an override):
  // the old SDK is in the lockfile and on this disk already, so it installs all the same.
  if (failed.some((s) => s.step === "install")) return "failed";
  if (failed.some((s) => s.before === "passes")) return "broken_by_upgrade";
  return failed.every((s) => s.before === "fails") ? "failing_before" : "failed";
}

/** The largest answer across the apps of a folder; unknown for one is unknown. */
async function unreleased(root: string, place: Place, shared: string[]): Promise<number | null> {
  const counts: number[] = [];
  for (const sha of place.shas) {
    const count = await unreleasedFiles(root, [place.dir, ...shared], sha);
    if (count === undefined) return null;
    counts.push(count);
  }
  return Math.max(...counts);
}

const otherSdks = (root: string, version: string, shared: string[]): OtherSdk[] =>
  shared.flatMap((dir) => {
    const has = installedSdk(join(root, dir));
    return has === undefined || has === version ? [] : [{ dir, version: has }];
  });

interface Checked {
  place: Place;
  steps: StepReport[];
}

const passed = ({ steps }: Checked, step: StepName): boolean =>
  steps.some((s) => s.step === step && s.ok);

/**
 * Everything that needs the unchanged code beside the clone: a second run of
 * each step that failed, and the build the upgraded one is compared with.
 */
async function holdAgainstBefore(
  work: Work,
  root: string,
  checked: Checked[]
): Promise<Map<Place, ScreensReport | null>> {
  const { opener } = work;
  const toOpen = checked.filter((c) => opener && passed(c, "build"));
  const failing = checked.filter(({ steps }) => steps.some((s) => !s.ok));
  const all = checked.filter((c) => toOpen.includes(c) || failing.includes(c));
  const places = all.map(({ place }) => place);
  const [first] = places;
  const screens = new Map<Place, ScreensReport | null>();
  if (!first) return screens;

  const before = beforeDir(work.dir, first.repo);
  const made = await ensureBefore(root, before);
  const old = made ? await installUnchanged(work, before, places) : undefined;
  await Promise.all(
    all.map(async (c) => {
      const { place, steps } = c;
      if (old) await compareWithBefore(work, place, before, old(place), steps);
      // Asked again: a build may have passed at its second try.
      if (!opener || !passed(c, "build")) return;
      const built = old && (await buildBefore(work, place, before, old(place)));
      screens.set(place, await work.turn(() => open(work, c, opener, built)));
    })
  );
  return screens;
}

/** Upgrade every place in one clone. */
export async function upgradeRepo(work: Work, places: Place[]): Promise<UpgradeReport[]> {
  const [first] = places;
  if (!first) return [];
  const root = cloneDir(work.dir, first.repo);
  const installed = await installUpgrade(work, root, places);
  const checked = await Promise.all(
    places.map(async (place): Promise<Checked> => {
      const head = installReport(installed(place), join(root, place.dir), work.version);
      return { place, steps: head.ok ? [head, ...(await check(work, place, root))] : [head] };
    })
  );
  const screens = await holdAgainstBefore(work, root, checked);

  const reports: UpgradeReport[] = [];
  // One at a time: each may fetch into the same clone.
  for (const { place, steps } of checked) {
    const shared = sharedPackages(root, place.dir);
    const report: UpgradeReport = {
      apps: place.apps,
      repo: place.repo,
      dir: place.dir,
      from: place.from,
      to: work.version,
      status: verdict(steps),
      steps,
      screens: screens.get(place) ?? null,
      other_sdks: otherSdks(root, work.version, shared),
      unreleased_files: await unreleased(root, place, shared),
      path: join(root, place.dir)
    };
    work.onDone(report);
    reports.push(report);
  }
  return reports;
}
