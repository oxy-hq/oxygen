/**
 * One first use of an app: opened on made-up data of its own, so that what one
 * run saves another does not find, used by the AI for one job, and what the AI
 * has to say about it afterwards.
 */

import { openDemo } from "../demo/open.js";
import { troubleIn } from "../demo/troubles.js";
import type { LocalApp } from "../local-app/app.js";
import { type Browser, newPage, openAt, type Viewport } from "../local-app/pages.js";
import type { ServedApp } from "../local-app/serve.js";
import { CliError, ExitCode } from "../util/errors.js";
import { askClaude, type Told } from "./claude.js";
import { type Failed, faultOf } from "./faults.js";
import { ACCOUNT, type Account, FIRST_USER, theJob } from "./prompts.js";
import { openScreen, type Screen, type Step } from "./screen.js";
import { serveScreen } from "./screen-server.js";

export interface RunPlan {
  app: LocalApp;
  /** For a process that lives on another day: the pages then do too. */
  now?: number;
  /** 1, 2 and so on: how a person names it. */
  number: number;
  viewport: Viewport;
  job: string;
  model?: string;
  onStep?: (step: Step) => void;
}

export interface Run extends Pick<RunPlan, "number" | "viewport"> {
  steps: Step[];
  account: Account;
  /** What failed in the app's own code, each time with the screen that came of it. */
  faults: Array<Failed & { step: Step }>;
  /** What else got no answer, or could not be made up. */
  gaps: string[];
  model: string;
  seconds: number;
  usd: number;
}

/** It is told of fewer moves than it has: the last ones are for finishing. */
const TOLD_MOVES = 50;
const MOST_MOVES = 60;
/** The moves end first, so that there is time to say what happened. */
const LIMIT_MS = 20 * 60_000;

/** An app that got no data at all is nothing to judge, and a run on it is wasted. */
function requireData(app: LocalApp, { log }: ServedApp, troubles: string[]): void {
  const asked = log.filter(({ kind }) => kind !== "frame" && kind !== "beacon");
  if (asked.length === 0 || asked.some(({ status }) => status < 400)) return;
  throw new CliError(`${app.name} got no made-up data, so there is nothing to use`, {
    code: ExitCode.FAILURE,
    detail: troubles[0],
    hint: "`oxyc demo` opens it, and shows what it asks for"
  });
}

/** Have the job done on `screen`, by nothing but looking at it and pressing. */
async function use(screen: Screen, { app, job, model }: RunPlan): Promise<Told<Account>> {
  const { viewport, steps } = screen;
  const served = await serveScreen(screen);
  try {
    return await askClaude<Account>({
      system: FIRST_USER,
      given: [
        { type: "image", png: (steps[0] as Step).look.png },
        { type: "text", text: theJob({ job, app: app.name, viewport, moves: TOLD_MOVES }) }
      ],
      schema: ACCOUNT,
      screen: served,
      model,
      limitMs: LIMIT_MS
    });
  } finally {
    await served.close();
  }
}

/** A question that failed is told as a call already, with the reason. */
const isTold = (gap: string): boolean => gap.includes(" could not be answered: ");

export async function runOnce(plan: RunPlan, browser: Browser): Promise<Run> {
  const { app, now, number, viewport, onStep } = plan;
  const demo = await openDemo(app, { now });
  let steps: Step[] = [];
  /** The app's own faults, and how many screens there were before each. */
  const failed: Array<[Failed, number]> = [];
  const troubles = new Set<string>();
  try {
    const served = await demo.serve({
      hear: (heard) => {
        const trouble = troubleIn(heard);
        const fault = faultOf(app, heard);
        if (fault) failed.push([fault, steps.length]);
        else if (trouble) troubles.add(trouble);
      }
    });
    const page = await newPage(browser, { viewport });
    await openAt(page, served.url);
    requireData(app, served, [...failed.map(([{ what }]) => what), ...troubles]);
    const screen = await openScreen(page, { viewport, mostMoves: MOST_MOVES, onStep });
    steps = screen.steps;
    const { answer: account, ...cost } = await use(screen, plan);
    const faults = failed.map(([fault, before]) => {
      return { ...fault, step: (steps[before] ?? steps.at(-1)) as Step };
    });
    const gaps = [...troubles, ...demo.sample.gaps().filter((gap) => !isTold(gap))];
    return { number, viewport, steps, account, faults, gaps, ...cost };
  } finally {
    await demo.close();
  }
}
