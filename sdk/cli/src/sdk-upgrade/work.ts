/** One run of `oxyc sdk upgrade`: where it works, and how. */

import { join } from "node:path";
import type { Run, Turn } from "./exec.js";
import type { Opener } from "./open-app.js";
import type { Place } from "./places.js";
import type { UpgradeReport } from "./upgrade.js";

export interface Work {
  /** Holds `repos/`, `before/`, `logs/` and `screens/`. */
  dir: string;
  version: string;
  turn: Turn;
  run: Run;
  /** Opens the apps; without it none is. */
  opener?: Opener;
  onDone: (report: UpgradeReport) => void;
}

const flat = (repo: string): string => repo.replace("/", "__");

export const cloneDir = (work: string, repo: string): string => join(work, "repos", flat(repo));
export const beforeDir = (work: string, repo: string): string => join(work, "before", flat(repo));

/** What the logs and pictures of an app are filed under. `+` is in no repository's name. */
export const folderOf = (place: Place): string =>
  [flat(place.repo), ...(place.dir === "." ? [] : place.dir.split("/"))].join("+");

export const logPath = (work: Work, place: Place, name: string): string =>
  join(work.dir, "logs", folderOf(place), `${name}.log`);
