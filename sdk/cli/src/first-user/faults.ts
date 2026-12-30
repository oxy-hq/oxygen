/**
 * What failed in the app's own code while the AI used it: a fact about the app,
 * which nobody has to look at a second time.
 */

import { faultIn, type Heard } from "../demo/troubles.js";
import type { LocalApp } from "../local-app/app.js";
import { functionEntry } from "../publish/manifest.js";
import type { Run } from "./run.js";
import type { Place } from "./second-look.js";

export interface Failed {
  /** Which call it was, how it ended, and the reason. */
  what: string;
  /** The app's own file, when it was one of its functions. */
  file?: string;
}

export interface Fault extends Failed {
  /** The screen that came of it, for each run that met it. */
  seen: Array<Pick<Place, "run" | "step">>;
}

/**
 * The app's own fault in a call, where that is proven. A function that was refused nothing and ends
 * in its own words may only wait for a row that nobody made up.
 */
export function faultOf(app: LocalApp, heard: Heard): Failed | undefined {
  const { call, run } = heard;
  if (run && run.thrown === undefined && run.refused.length === 0) return undefined;
  const what = faultIn(heard);
  return what === undefined
    ? undefined
    : { what, file: run && functionEntry(app.manifest, call.name) };
}

/** Each fault once, with a screen of every run that met it: over another value it is the same one. */
export function faultsOf(runs: Run[]): Fault[] {
  const all = new Map<string, Fault>();
  for (const run of runs) {
    for (const { step, ...failed } of run.faults) {
      const key = failed.what.replace(/"[^"]*"|\d+/g, "");
      const fault = all.get(key) ?? { ...failed, seen: [] };
      if (!fault.seen.some((one) => one.run === run)) fault.seen.push({ run, step });
      all.set(key, fault);
    }
  }
  return [...all.values()];
}
