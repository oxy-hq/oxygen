/**
 * Open both builds of an app, with and without the upgrade, and say what a
 * person would see change.
 *
 * Two different answers, and they are kept apart:
 *
 * - A PROBLEM is a screen that draws nothing, does not load or throws, and did
 *   not before. The upgrade broke it.
 * - A CHANGE is a screen that looks or reads differently. A new SDK may move
 *   its own components on purpose, so nothing here can call it wrong: both
 *   pictures are kept, for a person to look at.
 *
 * What both builds do the same is neither. With no server behind them
 * (`serve-build.ts`) some screens throw or stay empty whatever the SDK is.
 *
 * The browser is the promote checks' own (`checks/loads-browser.ts`): sandboxed,
 * with none of the person's credentials, able to reach this one local server and
 * nothing else. Screens are opened by address. Nothing is clicked.
 */

import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { pictureComparer } from "../checks/changes.js";
import { withGuardedBrowser } from "../checks/loads-browser.js";
import { type LoadsTarget, loadsTarget, VIEWPORTS } from "../checks/loads-target.js";
import { RUN_CLOCK } from "../checks/page-clock.js";
import { isChanged } from "../checks/pixel-compare.js";
import type { PwBrowser, PwChromium } from "../checks/playwright.js";
import { declaredScreens, linkedScreens, screenLabel, screenSlugs } from "../checks/screens.js";
import {
  openScreens,
  type PassOptions,
  type ScreensPass,
  type ScreenVisit
} from "../checks/screens-browser.js";
import { stepEnv } from "./exec.js";
import { LOCAL_APP, serveBuild } from "./serve-build.js";

/** The most screens opened per app: as many as the platform's own checks open. */
const MAX_SCREENS = 30;
/** How long a screen is waited for. */
interface Waits {
  /** To draw something. */
  drawMs: number;
  /** After that, to show what it shows when a request fails. */
  settleMs: number;
}
/** The files are local; the machine may be building three other apps. */
const WAITS: Waits = { drawMs: 8_000, settleMs: 1_000 };
/** When a build's remaining screens are left unopened, and when its browser is ended. */
const PASS_BUDGET_MS = 4 * 60_000;
const PASS_DEADLINE_MS = PASS_BUDGET_MS + 60_000;

const DREW_NOTHING = "drew nothing";

/** Where the browser comes from. */
export interface Opener {
  load: () => Promise<PwChromium>;
  /** {@link WAITS} unless a test shortens them. */
  waits?: Waits;
}

export interface AppBuilds {
  /** `<org>/<app>`: the address both builds were built for. */
  app: string;
  /** The folder of the build with the new SDK. */
  now: string;
  /** The folder of the unchanged code's build; absent when it does not build. */
  before?: string;
  /** The manifest's `checks.screens`; without it, the root page and what it links to. */
  declared: unknown;
  /** Where the pictures of a changed screen go. Emptied first. */
  pictures: string;
  log: string;
  opener: Opener;
}

export interface ChangedScreen {
  screen: string;
  viewport: string;
  /** Paths of the pictures. */
  before: string;
  after: string;
  /** The pixels that differ; null when only the text does. */
  diff: string | null;
}

export interface ScreensReport {
  /** Screens opened, each at desk and phone width. */
  opened: number;
  /** Screens the app links to or declares that were not opened. */
  not_opened: number;
  /** False when the unchanged code did not build, so there was nothing to compare with. */
  compared: boolean;
  changed: ChangedScreen[];
  /** Opened, but not comparable: they draw nothing without a server, or could not be pictured. */
  unjudged: string[];
}

export interface Opened {
  /** What is wrong with the new build and was not with the old one, and where. */
  problems: string[];
  screens: ScreensReport;
}

const at = (visit: ScreenVisit): string =>
  `${screenLabel(visit.path)} at ${visit.viewport.name} width`;

/** The same failure reads the same from two builds: no port, and no hash in a file's name. */
const settled = (text: string): string =>
  text.replace(/https?:\/\/127\.0\.0\.1:\d+/g, "").replace(/-[\w-]{8}(?=\.(?:m?js|css)\b)/g, "");

/**
 * What the minifier called something, in the messages that quote it. It picks
 * names anew for each build, so `t.map is not a function` comes back as `n.map`.
 */
const MINIFIED =
  /(?<![\w$.])[A-Za-z_$][\w$]{0,2}(?=\S* is not )|(?<=(?:access|of) ')[\w$]{1,3}(?=')/g;

const keyOf = (problem: string): string => problem.replace(MINIFIED, "_");

function problemsOf({ observed }: ScreenVisit): string[] {
  // What follows the dash is advice for a check against a deployment.
  if (observed.navigationError) return [settled(observed.navigationError.split(" — ")[0] ?? "")];
  const blank = observed.readyMs === null ? [DREW_NOTHING] : [];
  return Array.from(new Set([...blank, ...observed.pageErrors.map(settled)]));
}

/** Serve one build, open a browser that can reach nothing else, and run `work` with it. */
async function withBuild<T>(
  { app, opener }: AppBuilds,
  folder: string,
  work: (browser: PwBrowser, target: LoadsTarget) => Promise<T>
): Promise<T> {
  const served = await serveBuild(folder, app);
  try {
    const target = loadsTarget({
      pageUrl: served.url,
      deployment: served.origin,
      credential: {},
      appId: LOCAL_APP.appId,
      workspaceId: LOCAL_APP.projectId,
      environment: LOCAL_APP.environment,
      expectedBuild: LOCAL_APP.buildId,
      // One clock for both builds, or every screen that shows the time has changed.
      clockAt: RUN_CLOCK,
      waitMs: (opener.waits ?? WAITS).drawMs
    });
    return await withGuardedBrowser(
      served.origin,
      { load: opener.load, env: stepEnv(), deadlineMs: PASS_DEADLINE_MS },
      (browser) => work(browser, target)
    );
  } finally {
    await served.close();
  }
}

const passOptions = ({ opener }: AppBuilds): PassOptions => ({
  settleMs: (opener.waits ?? WAITS).settleMs,
  capture: true,
  until: Date.now() + PASS_BUDGET_MS
});

/** What one build showed. */
interface Look {
  /** The screens to open, past the limit too. */
  wanted: string[];
  /** Those, and every other one a page that was opened links to. */
  named: Set<string>;
  pass: ScreensPass;
}

/** Links are read here, against the address they were served at: the next build has another. */
const lookOf = (wanted: string[], pass: ScreensPass, target: LoadsTarget): Look => ({
  wanted,
  named: new Set([...wanted, ...linkedScreens(pass.links, target)]),
  pass
});

/** The screens the app declares, or else the root and what it links to. */
async function screensToOpen(
  builds: AppBuilds,
  browser: PwBrowser,
  target: LoadsTarget
): Promise<string[]> {
  const declared = declaredScreens(builds.declared, target, Number.POSITIVE_INFINITY);
  if (declared) return declared.paths;
  const options = { ...passOptions(builds), capture: false };
  return linkedScreens((await openScreens(browser, target, [""], 1, options)).links, target);
}

async function lookAtOld(
  builds: AppBuilds,
  browser: PwBrowser,
  target: LoadsTarget
): Promise<Look> {
  const wanted = await screensToOpen(builds, browser, target);
  const options = passOptions(builds);
  return lookOf(wanted, await openScreens(browser, target, wanted, MAX_SCREENS, options), target);
}

/** The new build, at the old one's screens: a link the upgrade lost is a difference to see. */
async function lookAtNew(
  builds: AppBuilds,
  browser: PwBrowser,
  target: LoadsTarget,
  old: Look | undefined
): Promise<Look> {
  const wanted = old?.wanted ?? (await screensToOpen(builds, browser, target));
  const drewBefore = (visit: ScreenVisit) => {
    const before = counterpart(old, visit);
    return !before || !problemsOf(before).includes(DREW_NOTHING);
  };
  const options: PassOptions = {
    ...passOptions(builds),
    // A build that stops drawing does so on every screen: one is the answer, and
    // each of the others would be waited for in full.
    onVisit: async (visit) => {
      if (problemsOf(visit).includes(DREW_NOTHING) && drewBefore(visit)) options.until = 0;
    }
  };
  return lookOf(wanted, await openScreens(browser, target, wanted, MAX_SCREENS, options), target);
}

const counterpart = (old: Look | undefined, visit: ScreenVisit): ScreenVisit | undefined =>
  old?.pass.visits.find((v) => v.path === visit.path && v.viewport.name === visit.viewport.name);

interface Judged {
  visit: ScreenVisit;
  fresh: string[];
  /** Wrong before as well. */
  shared: string[];
  /** Wrong on a screen the unchanged build was not opened at: nobody's fault that is known. */
  unknown: string[];
  changed?: ChangedScreen;
  /** Both pictures were there to compare. */
  comparable: boolean;
  /** Pixels that differ between them. */
  differing: number;
}

type Comparer = Awaited<ReturnType<typeof pictureComparer>>;

/** Hold one screen of the new build against the same screen of the old one, `old`. */
async function judge(
  visit: ScreenVisit,
  old: Look | undefined,
  comparer: Comparer,
  file: string
): Promise<Judged> {
  const before = counterpart(old, visit);
  const known = new Set((before ? problemsOf(before) : []).map(keyOf));
  const problems = problemsOf(visit);
  const shared = problems.filter((problem) => known.has(keyOf(problem)));
  const others = problems.filter((problem) => !known.has(keyOf(problem)));
  // The old build ran out of time before this screen. Without any old build it is all there is.
  const missed = old !== undefined && !before;
  const judged: Judged = {
    visit,
    fresh: missed ? [] : others,
    unknown: missed ? others : [],
    shared,
    comparable: Boolean(before?.shot && visit.shot) && !shared.includes(DREW_NOTHING),
    differing: 0
  };
  if (!judged.comparable || !before?.shot || !visit.shot) return judged;
  const found = await comparer.compare(before.shot, visit.shot);
  judged.differing = found.differing;
  // A short word that changed is too few pixels to count as a changed picture.
  if (!isChanged(found) && before.text === visit.text) return judged;
  const keep = (name: string, bytes: Uint8Array): string => {
    const path = `${file}-${name}.png`;
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, bytes);
    return path;
  };
  judged.changed = {
    screen: screenLabel(visit.path),
    viewport: visit.viewport.name,
    before: keep("before", before.shot),
    after: keep("after", visit.shot),
    diff: found.diff ? keep("diff", Buffer.from(found.diff, "base64")) : null
  };
  return judged;
}

/** Each new problem once, with where it was seen: one fault shows on every screen. */
function problemsIn(judged: Judged[]): string[] {
  const seen = new Map<string, string[]>();
  for (const { visit, fresh } of judged) {
    for (const problem of fresh) seen.set(problem, [...(seen.get(problem) ?? []), at(visit)]);
  }
  return Array.from(seen, ([problem, [first, ...more]]) =>
    more.length > 0 ? `${problem} (${first}, and ${more.length} more)` : `${problem} (${first})`
  );
}

/** How many screens were opened at both widths, and how many the app names were not. */
function countOf(first: Look, now: ScreensPass): { opened: number; not_opened: number } {
  const visits = (path: string) => now.visits.filter((visit) => visit.path === path).length;
  const opened = now.list.paths.filter((path) => visits(path) === VIEWPORTS.length).length;
  return { opened, not_opened: first.named.size - opened };
}

function lineOf({ visit, fresh, shared, unknown, changed, comparable, differing }: Judged): string {
  const parts = [
    ...fresh.map((problem) => `NEW: ${problem}`),
    ...shared.map((problem) => `before the upgrade too: ${problem}`),
    ...unknown.map((problem) => `not opened before the upgrade, so it may be old: ${problem}`),
    changed
      ? `looks different (${differing} px)`
      : comparable
        ? `looks the same (${differing} px differ)`
        : "not compared"
  ];
  return `${at(visit)}: ${parts.join("; ")}`;
}

/** Open the unchanged build, then the upgraded one, and compare them screen by screen. */
export async function openApp(builds: AppBuilds): Promise<Opened> {
  const { before, now, pictures, log } = builds;
  rmSync(pictures, { recursive: true, force: true });
  const old = before
    ? await withBuild(builds, before, (browser, target) => lookAtOld(builds, browser, target))
    : undefined;
  return withBuild(builds, now, async (browser, target) => {
    const look = await lookAtNew(builds, browser, target, old);
    const { pass } = look;
    const slugs = screenSlugs(pass.list.paths);
    const comparer = await pictureComparer(browser);
    const judged: Judged[] = [];
    for (const visit of pass.visits) {
      const file = join(pictures, `${slugs.get(visit.path)}-${visit.viewport.name}`);
      judged.push(await judge(visit, old, comparer, file));
    }
    writeFileSync(log, `${judged.map(lineOf).join("\n")}\n`);
    return {
      problems: problemsIn(judged),
      screens: {
        ...countOf(old ?? look, pass),
        compared: old !== undefined,
        changed: judged.flatMap(({ changed }) => changed ?? []),
        unjudged: old ? judged.filter((j) => !j.comparable).map(({ visit }) => at(visit)) : []
      }
    };
  });
}
