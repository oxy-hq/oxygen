/**
 * What was found, for a program: `--json` prints it. It is kept beside the
 * report too, with every screen it speaks of as a picture, so that an agent can
 * read and see what a person was shown.
 */

import { writeFileSync } from "node:fs";
import { join } from "node:path";
import type { Fault } from "./faults.js";
import type { FirstUse } from "./first-user.js";
import type { Point } from "./points.js";
import { WHAT_IS_REAL } from "./say.js";

const pictureIn = (dir: string, { run, step }: Fault["seen"][number]): string =>
  join(dir, `run-${run.number}-step-${step.n}.png`);

export function asJson(use: FirstUse): string {
  const { faults, points, more, leftOut, runs, dir, ...rest } = use;
  const at = (place: Fault["seen"][number]) => ({
    step: place.step.n,
    picture: pictureIn(dir, place)
  });
  const said = ({ title, reason, claims }: Point) => ({
    title,
    reason,
    said: claims.map(({ run, point, shown }) => ({
      run: run.number,
      words: point.words,
      seen: shown.map((place) => ({ text: place.text, ...at(place) }))
    }))
  });
  const found = {
    data: WHAT_IS_REAL,
    faults: faults.map(({ seen, ...fault }) => ({
      ...fault,
      seen: seen.map((place) => ({ run: place.run.number, ...at(place) }))
    })),
    points: points.map(said),
    more: more.map(said),
    leftOut: leftOut.map(said),
    runs: runs.map(({ steps, viewport, account, number, model, seconds, usd }) => ({
      ...{ number, screen: viewport.name, steps: steps.length, model, seconds, usd },
      ...{ done: account.done, result: account.result }
    })),
    ...rest,
    report: join(dir, "index.html")
  };
  return JSON.stringify(found, null, 2);
}

/** Beside the report: the same as JSON, and every screen a point is about, as the AI saw it. */
export function keepAsJson(use: FirstUse): void {
  const claims = [...use.points, ...use.more, ...use.leftOut].flatMap((point) => point.claims);
  const broken = use.faults.flatMap(({ seen }) => seen);
  for (const place of [...broken, ...claims.flatMap(({ shown }) => shown)]) {
    writeFileSync(pictureIn(use.dir, place), place.step.look.png);
  }
  writeFileSync(join(use.dir, "found.json"), `${asJson(use)}\n`);
}
