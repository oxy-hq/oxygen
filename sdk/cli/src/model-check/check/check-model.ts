/** The whole check: this folder against the live version, for every app beside the data model. */

import { posix } from "node:path";
import { type Both, bothVersions } from "../both-versions.js";
import { fillsTables, isFollowed } from "../model/builds.js";
import { type Broken, type DataModel, isTopic, isView } from "../model/data-model.js";
import { Engine } from "../model/engine.js";
import { isInside } from "../run/resolve.js";
import { type Changes, changesBetween } from "./changes.js";
import {
  type AppName,
  type Failing,
  type Failures,
  failuresBetween,
  nameOf,
  type Where
} from "./failures.js";
import { orEmpty, sameModel, type Version, VersionReader } from "./version.js";

export interface AskingApp extends AppName {
  /** How many different questions it puts to the data model. */
  questions: number;
  /** No file of it is changed by this branch, nor one that it imports. */
  untouched: boolean;
}

/** Something for which the platform refuses the whole data model. */
export interface RefusedFor extends Broken {
  /** The live data model has the same fault. */
  already: boolean;
  /** The places that ask for it. */
  at: Where[];
}

/** What two versions tell, wherever they come from. */
export interface Checked extends Failures, Changes {
  /** The files that are not the same, by kind. Of `config`, only what it says of databases counts. */
  files: { views: string[]; topics: string[]; sql: string[]; config: string[] };
  /** The apps that ask the data model something. */
  apps: AskingApp[];
  /** The other apps, in which no question to it was found. */
  others: AppName[];
  broken: RefusedFor[];
  /** Places whose question could not be read in full. */
  partly: Where[];
  /** Sources that could not be read at all. */
  unread: string[];
  /** Sources that ask for something, and that no import was found to lead to. */
  unreached: string[];
  /** How many SQL texts the apps write themselves; nobody checks those here. */
  sqlTexts: number;
  /** Files that this branch changed whose SQL fills tables, and is not followed to the numbers behind. */
  unfollowed: string[];
  /** There is no data model left, or none yet. */
  isEmpty: boolean;
  /** The live version has none: all of it comes with this branch. */
  isFirst: boolean;
}

export interface ModelCheck extends Checked, Omit<Both, "live" | "now" | "touched"> {
  against: string;
  seconds: number;
}

/** The files of the data models that differ, with those that came and went. */
function changedFiles(now: Version, live: Version): Checked["files"] {
  const differ = (pick: (version: Version) => string[]): string[] =>
    [...new Set([...pick(now), ...pick(live)])]
      .filter((path) => now.files.read(path) !== live.files.read(path))
      .sort();
  const written =
    (isOne: (path: string) => boolean) =>
    ({ files, models }: Version): string[] =>
      files.paths().filter((path) => isOne(path) && models.some(({ dir }) => isInside(path, dir)));
  const databasesOf = ({ databases }: DataModel): string => JSON.stringify([...databases.values()]);
  return {
    views: differ(written(isView)),
    topics: differ(written(isTopic)),
    sql: differ(({ models, definitions }) =>
      models.flatMap((model) => [...definitions(model).sqlFiles])
    ),
    config: now.models
      .filter((model) => {
        const other = sameModel(model, now, live);
        return other && databasesOf(other) !== databasesOf(model);
      })
      .map(({ config }) => config)
  };
}

function askingApps(now: Version, live: Version, touched: readonly string[]): AskingApp[] {
  return now.apps.flatMap((reading) => {
    const questions = reading.asked.reduce((sum, { questions: all }) => sum + all.length, 0);
    const own = nameOf(reading);
    // The same reading is handed on when no source of the app differs.
    const untouched =
      live.apps.includes(reading) && !touched.some((path) => isInside(path, own.dir));
    return questions > 0 ? [{ ...own, questions, untouched }] : [];
  });
}

function refusedFor(now: Version, live: Version, { willFail }: Pick<Failures, "willFail">) {
  // A file that only one of the two has may have moved: its name is what is left of it.
  const mayMove = (path: string): boolean => now.files.has(path) !== live.files.has(path);
  const keyOf = ({ path, why }: Broken): string =>
    `${mayMove(path) ? posix.basename(path) : path}\n${why}`;
  const before = new Set(
    live.models.flatMap(({ broken, misspelt }) => [...broken, ...misspelt]).map(keyOf)
  );
  return now.models
    .flatMap(({ broken, misspelt }) => [
      ...broken,
      // The platform took it in the live version: it reads that word another way than the engine here.
      ...misspelt.filter((each) => !before.has(keyOf(each)))
    ])
    .map((broken) => ({
      ...broken,
      already: before.has(keyOf(broken)),
      at: willFail.filter(({ file }) => file === broken).flatMap(({ at }) => at)
    }));
}

/** Whether a file has SQL that fills tables, and not all of it is followed here. An app's own is its business. */
function isUnfollowed({ files, apps, models, definitions }: Version, path: string): boolean {
  const text = files.read(path) ?? "";
  const isHalf = (model: DataModel): boolean =>
    isInside(path, model.dir) && !(definitions(model).sqlFiles.has(path) && isFollowed(text));
  return (
    fillsTables(path, text) &&
    models.some(isHalf) &&
    !apps.some(({ app }) => isInside(path, app.dir))
  );
}

/** All that is asked for and fails. */
const namesIn = (faults: readonly Failing[]): Set<string> =>
  new Set(faults.flatMap(({ asked }) => asked));

const hasNoModel = ({ models }: Version): boolean =>
  models.every(({ views, topics, broken }) => views.size + topics.size + broken.length === 0);

/** Whether this branch breaks something that works in the live version. */
export const breaksSomething = ({ willFail, broken }: Pick<Checked, "willFail" | "broken">) =>
  [...willFail, ...broken].some(({ already }) => !already);

/** Holds one version against another; between the two, the files `touched` changed. */
export function checkBetween(
  after: Version,
  before: Version,
  engine: Engine,
  touched: readonly string[]
): Checked {
  const [now, live] = [orEmpty(after, before), orEmpty(before, after)];
  const failures = failuresBetween(now, live, engine);
  const broken = new Set<unknown>(now.models.flatMap((model) => model.broken));
  const files = changedFiles(now, live);
  const isSame = Object.values(files).every((paths) => paths.length === 0);
  // What fails for the fault of a whole file is told with that file.
  const isOwn = ({ file }: Failing): boolean => !broken.has(file);
  const willFail = failures.willFail.filter(isOwn);
  return {
    ...failures,
    willFail,
    stillAsked: failures.stillAsked.filter(isOwn),
    ...(isSame
      ? { changed: [], onTrust: [] }
      : changesBetween(now, live, engine, namesIn(willFail))),
    files,
    apps: askingApps(now, live, touched),
    others: now.apps.filter(({ asked }) => asked.length === 0).map(nameOf),
    broken: refusedFor(now, live, failures),
    partly: now.apps.flatMap((reading) =>
      reading.asked
        .filter(({ partly, questions }) => partly || questions.length === 0)
        .map(({ spot }) => ({ ...spot, app: nameOf(reading) }))
    ),
    unread: now.apps.flatMap(({ unread }) => unread),
    unreached: now.apps.flatMap(({ unreached }) => unreached),
    sqlTexts: now.apps.reduce((sum, { sqlTexts }) => sum + sqlTexts, 0),
    unfollowed: touched.filter((path) => [now, live].some((each) => isUnfollowed(each, path))),
    isEmpty: hasNoModel(now),
    isFirst: hasNoModel(live)
  };
}

export function checkVersions(
  { now, live, touched }: Pick<Both, "now" | "live" | "touched">,
  engine: Engine
): Checked {
  const reader = new VersionReader(engine);
  const before = reader.read(live);
  return checkBetween(reader.read(now, before), before, engine, touched);
}

export async function checkModel(top: string, against: string): Promise<ModelCheck> {
  const started = performance.now();
  const { live, now, touched, ...how } = bothVersions(top, against);
  const checked = checkVersions({ live, now, touched }, await Engine.start());
  const seconds = Math.round((performance.now() - started) / 100) / 10;
  return { against, ...how, ...checked, seconds };
}
