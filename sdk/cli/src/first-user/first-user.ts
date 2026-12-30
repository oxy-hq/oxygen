/**
 * `oxyc first-user`: an AI does the customer's job on the screen before the
 * customer opens the app.
 *
 * It uses the person's own Claude Code, the app as it is built here, and rows
 * that are made up. It finds what somebody meets who has never seen the app. It
 * does not stand in for the customer, and it decides nothing.
 */

import { mkdtempSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { messageOf } from "../local-app/answers.js";
import type { LocalApp } from "../local-app/app.js";
import { DESK, PHONE, withBrowser } from "../local-app/pages.js";
import * as log from "../ui/log.js";
import { ensureDir, oxycCacheDir, slugifyForPath } from "../util/paths.js";
import { keepAsJson } from "./as-json.js";
import { NoAnswer } from "./claude.js";
import { type Fault, faultsOf } from "./faults.js";
import { liveLines } from "./live.js";
import { madeApart } from "./made-apart.js";
import { asSaid, type Sorted, sorted } from "./points.js";
import { today } from "./prompts.js";
import { reportOf } from "./report.js";
import { type Run, type RunPlan, runOnce } from "./run.js";
import { priced } from "./say.js";
import { type Claim, claimsOf, lookAgain, type SecondLook } from "./second-look.js";

export interface FirstUserOptions extends Pick<RunPlan, "app" | "now" | "job" | "model"> {
  /** How many use it, side by side. */
  runs: number;
  /** Where all of them use it. When absent they take turns, beginning at a desk. */
  screen?: "desk" | "phone";
}

/** What was made of the points, and what that cost. */
interface Found extends Sorted {
  /** At list price. */
  usd: number;
  /** Why there was no second look, when there was none. */
  unchecked?: string;
}

export interface FirstUse extends Found {
  app: string;
  job: string;
  /** The day it was for the app. */
  day: string;
  runs: Run[];
  /** The runs that broke off, and why. */
  brokeOff: string[];
  /** What failed in the app's own code. */
  faults: Fault[];
  /** What else got no answer, or could not be made up. */
  gaps: string[];
  /** The folder of the report and what is beside it. */
  dir: string;
  /** From the first look to the report. */
  seconds: number;
}

/** Every use has a folder of its own, so that an earlier report stays. */
function folderFor({ orgSlug, slug }: LocalApp): string {
  const ofApp = join(oxycCacheDir(), "first-user", slugifyForPath(`${orgSlug}-${slug}`));
  return mkdtempSync(join(ensureDir(ofApp), `${new Date().toISOString().slice(0, 10)}-`));
}

/** What a session took that gave no answer. */
const lostOn = (cause: unknown): number => (cause instanceof NoAnswer ? cause.usd : 0);

/** All runs at once. One that breaks off is told of and paid for, and the others count. */
async function runAll({ runs, screen, ...plan }: FirstUserOptions) {
  const turns = { desk: [DESK], phone: [PHONE], both: [DESK, PHONE] }[screen ?? "both"];
  const live = liveLines(runs);
  const brokeOff: string[] = [];
  let usd = 0;
  const settled = await withBrowser({ dir: plan.app.dir }, (browser) =>
    Promise.allSettled(
      Array.from({ length: runs }, async (_, index) => {
        const viewport = turns[index % turns.length] ?? DESK;
        const number = index + 1;
        const say = (words: string) => `run ${number}, ${viewport.name.padEnd(5)}  ${words}`;
        const onStep: RunPlan["onStep"] = ({ n, why }) => live.at(index, say(`${n}  ${why}`));
        live.at(index, say("opening it on made-up data"));
        try {
          const run = await runOnce({ ...plan, number, viewport, onStep }, browser);
          const end = run.account.done ? "job done" : "gave up";
          const steps = run.steps.length === 1 ? "1 step" : `${run.steps.length} steps`;
          live.over(index, say(`${steps}, ${end}`));
          usd += run.usd;
          return run;
        } catch (cause) {
          live.over(index, say("broke off"));
          usd += lostOn(cause);
          brokeOff.push(`Run ${number}, ${viewport.name}, broke off: ${messageOf(cause)}`);
          throw cause;
        }
      })
    )
  );
  const done = settled.flatMap((one) => (one.status === "fulfilled" ? [one.value] : []));
  const [first] = settled;
  if (done.length === 0 && first?.status === "rejected") {
    if (usd > 0) log.warn(`no run came to an end; what they did cost ${priced(usd)}`);
    throw first.reason;
  }
  for (const line of brokeOff) log.warn(line);
  return { runs: done, brokeOff, usd };
}

/** What the runs said, as they said it. */
function asTheySaid(claims: Claim[], unchecked: string, usd = 0): Found {
  const said = claims.map((claim) => asSaid(claim, "Nobody looked at it a second time."));
  return { points: said.slice(0, 3), more: said.slice(3), leftOut: [], unchecked, usd };
}

/** The second look. What the runs found is not lost with it: `report` has it as it was said. */
async function checked(claims: Claim[], look: SecondLook, report: string): Promise<Found> {
  const looking = log.step(`a second look at the ${claims.length} points and their pictures`);
  const stopped = () => {
    looking.done("stopped");
    log.warn(`nobody checked what the runs said; it is in ${report}`);
  };
  process.once("exit", stopped);
  try {
    const { answer, usd } = await lookAgain(claims, look);
    looking.done();
    return { ...sorted(claims, answer.verdicts), usd };
  } catch (cause) {
    const unchecked = messageOf(cause);
    looking.done("none");
    log.warn(`there was no second look (${unchecked}), so a point may be wrong`);
    return asTheySaid(claims, unchecked, lostOn(cause));
  } finally {
    process.off("exit", stopped);
  }
}

export async function firstUse(options: FirstUserOptions): Promise<FirstUse> {
  const { app, job, model } = options;
  const began = Date.now();
  // Before the runs: what cannot be read is found out while nothing is spent.
  const apart = madeApart(app);
  const { runs, brokeOff, usd } = await runAll(options);
  const claims = claimsOf(runs);
  const faults = faultsOf(runs);
  const gaps = [...new Set(runs.flatMap((run) => run.gaps))];
  const dir = folderFor(app);
  const report = join(dir, "index.html");
  const written = (found: Found): FirstUse => {
    const seconds = Math.round((Date.now() - began) / 1000);
    const of = { app: app.name, job, day: today(), runs, brokeOff, faults, gaps, dir, seconds };
    const use = { ...found, ...of, usd: usd + found.usd };
    writeFileSync(report, reportOf(use));
    keepAsJson(use);
    return use;
  };
  if (claims.length === 0) return written({ ...sorted([], []), usd: 0 });
  // Before the second look as well: whoever stops it has paid for what the runs found.
  written(asTheySaid(claims, "it was not finished"));
  const look = { app: app.name, job, faults: faults.map(({ what }) => what), gaps, apart, model };
  return written(await checked(claims, look, report));
}
