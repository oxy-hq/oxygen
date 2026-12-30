/**
 * Two versions of one app on the same made-up data: what is not the same on
 * their screens.
 */

import { moveClock } from "../demo/clock.js";
import { type AnswerSource, firstOf, frameAnswers } from "../local-app/answers.js";
import { type LocalApp, localApp } from "../local-app/app.js";
import { type Browser, DESK, PHONE, type Viewport, withBrowser } from "../local-app/pages.js";
import { serveApp } from "../local-app/serve.js";
import { sampleData } from "../sample-data/index.js";
import * as log from "../ui/log.js";
import { aboveAll, brokenIn, leftBy, notesOn } from "./notes.js";
import type { Both } from "./shapes.js";
import { isSame, type ScreenSummary, summaryOf } from "./summary.js";
import { type SampleSource, tellBoth } from "./told.js";
import { builtVersion, type Version, versionsOf } from "./versions.js";
import { openViewer } from "./viewer.js";
import { type Walk, walkBoth } from "./walk.js";

export interface CompareOptions {
  /** The app's folder. */
  dir: string;
  /** The old version: a commit, a tag or a branch. Where the branch left the main one when absent. */
  before?: string;
  /** The new version. The folder as it is now when absent. */
  after?: string;
  /** The instant it is on every page's clock and in the data. This morning when absent. */
  clock?: number;
}

export interface Comparison {
  app: string;
  before: Version;
  after: Version;
  /** What a person has to know before the rest. */
  above: string[];
  /** What only the old version asks for its numbers: the new one has them from somewhere else. */
  leftSources: string[];
  /** The screens of the new version that do not open well, and did before. */
  broken: string[];
  screens: ScreenSummary[];
  /** The screens only one version has. */
  newScreens: string[];
  goneScreens: string[];
  /** What a person has to know to read the rest rightly. */
  notes: string[];
}

/** Nobody would tell the two versions apart. */
export const isUnchanged = ({ screens, newScreens, goneScreens }: Comparison): boolean =>
  screens.every(isSame) && newScreens.length + goneScreens.length === 0;

/** What was found, and the pictures of it. */
export interface Compared {
  comparison: Comparison;
  walk: Walk;
}

/** Late morning in California, today: the clock of every page, whenever it is run. */
function thisMorning(): number {
  const today = new Date();
  return Date.UTC(today.getUTCFullYear(), today.getUTCMonth(), today.getUTCDate(), 18);
}

/** On a phone's own screen a letter is made of more pixels, and its picture is a small one. */
const SHARP = 2;

/** Look at both versions, served at `urls`, at a desk and on a phone. */
async function walkIn(
  browser: Browser,
  urls: Both<string>,
  app: LocalApp,
  clock: number
): Promise<Walk> {
  const viewersAt = async (viewport: Viewport, scale?: number) => {
    const open = (url: string) => openViewer(browser, { url, viewport, scale, clock });
    return [await open(urls[0]), await open(urls[1])] as const;
  };
  const viewers = { desk: await viewersAt(DESK), phone: await viewersAt(PHONE, SHARP) };
  let doing: ReturnType<typeof log.step> | undefined;
  const walk = await walkBoth(viewers, app, (label) => {
    doing?.done();
    doing = log.step(`look at ${label}`);
  });
  doing?.done();
  return walk;
}

/** Compare two versions of the app in `dir`, screen by screen. */
export async function compareVersions(
  { dir, before: old, after: now, clock = thisMorning() }: CompareOptions,
  sample: SampleSource = sampleData
): Promise<Compared> {
  // A folder without an app is said to be one, before git is asked about it.
  localApp(dir);
  const versions = versionsOf(dir, old, now);
  // The new one first: what a person just wrote is the likelier not to build.
  const after = builtVersion(dir, versions.after);
  const apps = [builtVersion(dir, versions.before), after] as const;
  // An app's own tables ask this process what time it is.
  const clockBack = moveClock(clock);
  const open: Array<{ close(): Promise<unknown> }> = [];
  try {
    const told = await tellBoth(apps, sample, clock);
    open.unshift(told);
    const serve = async (app: LocalApp, source: AnswerSource): Promise<string> => {
      const served = await serveApp(app, { answer: firstOf(frameAnswers(app), source) });
      open.unshift(served);
      return served.url;
    };
    const { sources } = told.answers;
    const urls = [await serve(apps[0], sources[0]), await serve(after, sources[1])] as const;
    const walk = await withBrowser({ dir }, (browser) => walkIn(browser, urls, after, clock));
    const labelsOf = (version: 0 | 1) =>
      walk.alone.filter((screen) => screen.version === version).map(({ label }) => label);
    const comparison = {
      app: after.name,
      ...versions,
      above: aboveAll(told, walk),
      leftSources: leftBy(told, walk),
      broken: brokenIn(walk),
      screens: walk.screens.map(summaryOf),
      newScreens: labelsOf(1),
      goneScreens: labelsOf(0),
      notes: notesOn(dir, versions, told, walk)
    };
    return { comparison, walk };
  } finally {
    for (const one of open) await one.close();
    clockBack();
  }
}
