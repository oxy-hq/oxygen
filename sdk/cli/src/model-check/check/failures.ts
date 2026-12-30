/** Which questions fail, against the new data model and against the live one. */

import { fieldsNamedIn, type Question } from "../asks/question.js";
import type { AppReading, Spot } from "../asks/read-app.js";
import { type DataModel, modelNear } from "../model/data-model.js";
import type { Engine } from "../model/engine.js";
import { type Fault, faultsOf } from "../model/faults.js";
import { isAhead, lostBy } from "../model/not-filled.js";
import { sameModel, type Version } from "./version.js";
import { onlyOnce, together, viewOf } from "./words.js";

export interface AppName {
  name: string;
  slug: string;
  dir: string;
}

/** A place in an app that a line of the report is about. */
export interface Where extends Spot {
  app: AppName;
}

/** What is wrong for the same reason at the same places. */
export interface Failing extends Omit<Fault, "asked"> {
  /** The fields that were asked for; or one view, or one topic. */
  asked: string[];
  at: Where[];
}

/** What is right once something else has happened, with the new SQL files that must run for it. */
export interface Early extends Failing {
  runFirst: string[];
}

export interface Failures {
  /** Asked now, and refused by the data model as it is now. */
  willFail: (Failing & {
    /** The live app has the same fault against the live data model. */
    already: boolean;
  })[];
  /** Answered by the live data model, and by the new one not before new SQL has run. */
  unfilled: Early[];
  /** Answered by the data model as it is now, and not by the live one. */
  waiting: Early[];
  /** Asked by the live app and no longer by the new one, and refused by the data model as it is now. */
  stillAsked: Failing[];
  /** What failed until now, and does not any more. */
  repaired: Failing[];
}

export const nameOf = ({ app: { name, slug, dir } }: AppReading): AppName => ({ name, slug, dir });

/** One question that is refused, at the place that asks it. */
interface Refusal {
  fault: Fault;
  question: Question;
  where: Where;
}

/** What `faultsIn` finds when the apps of one version ask the data model of another. */
function refusals(
  { apps }: Version,
  { models }: Version,
  faultsIn: (question: Question, model: DataModel) => Fault[]
): Refusal[] {
  return apps.flatMap((reading) => {
    const model = modelNear(models, reading.app.dir);
    if (!model) return [];
    return reading.asked.flatMap(({ spot, questions }) => {
      const where = { ...spot, app: nameOf(reading) };
      return questions.flatMap((question) =>
        faultsIn(question, model).map((fault) => ({ fault, question, where }))
      );
    });
  });
}

/** Tells which views of a question take something from a table that only new SQL puts there. */
function unfilledFor(now: Version, live: Version) {
  const known = new Map<string, boolean>();
  return (question: Question, model: DataModel): Fault[] =>
    fieldsNamedIn(question).flatMap(({ name }) => {
      const other = sameModel(model, now, live);
      if (!other) return [];
      const key = `${model.dir} ${name}`;
      const isEarly =
        known.get(key) ?? isAhead(name, now.definitions(model), live.definitions(other));
      known.set(key, isEarly);
      const why = "it reads columns that its table does not have yet";
      return isEarly ? [{ about: "view", asked: viewOf(name), why }] : [];
    });
}

/** Tells what a question reads from a column that its table does not have, or not once new SQL has run. */
function lostFor(now: Version, live: Version) {
  return (question: Question, model: DataModel): Fault[] =>
    fieldsNamedIn(question).flatMap(({ name }) => {
      const other = sameModel(model, now, live);
      const lost = other && lostBy(name, now.definitions(model), live.definitions(other));
      if (!lost) return [];
      const { column, path } = lost;
      const lacks = path ? `${path} leaves that out from its next run on` : "no table there has it";
      const why = `it reads the column \`${column}\`, and ${lacks}`;
      return [{ about: "field", asked: name, why, file: lost.at }];
    });
}

/** Two apps may share the code of a place, and each is told of. */
const placeOf = ({ where: { app, path, line } }: Refusal): string =>
  [app.dir, path, line].join("\n");

const dirsOf = ({ apps }: Version): Set<string> => new Set(apps.map(({ app }) => app.dir));

/**
 * Where each live app is by now: in its folder, or, when that is gone, in a new
 * one with its slug. Of two with one slug it is the one of its organization.
 */
function homesOf(live: Version, now: Version): Map<string, string> {
  const [before, after] = [dirsOf(live), dirsOf(now)];
  const moved = now.apps.filter(({ app }) => !before.has(app.dir));
  const homes = new Map<string, string>();
  for (const { app } of live.apps) {
    const alike = moved.filter((each) => each.app.slug === app.slug);
    const own = alike.find((each) => each.app.org === app.org) ?? alike[0];
    const home = after.has(app.dir) ? app : own?.app;
    if (home) homes.set(app.dir, home.dir);
  }
  return homes;
}

/** The same fault of the same app, whichever of its places has it. */
const keyIn =
  (homes: ReadonlyMap<string, string>) =>
  ({ fault: { asked, why }, where: { app } }: Refusal): string =>
    [homes.get(app.dir) ?? app.dir, asked, why].join("\n");

/** Faults with every place they hit; those of one kind at the same places are one. */
function listed(refused: readonly Refusal[]): Failing[] {
  const faults = together(refused, ({ fault: { asked, why } }) => `${asked}\n${why}`);
  const alike = together(faults.values(), (own) => {
    const { about, why, file } = own[0]?.fault ?? {};
    return [about, why, file?.path, ...onlyOnce(own.map(placeOf))].join("\n");
  });
  return [...alike.values()].flatMap(([own = [], ...others]) => {
    const [first] = own;
    if (!first) return [];
    const asked = [own, ...others].map((each) => each[0]?.fault.asked ?? "");
    const at = [...new Map(own.map((each) => [placeOf(each), each.where])).values()];
    return [{ ...first.fault, asked, at }];
  });
}

/** The new SQL behind questions of one app. */
function newSqlBehind(refused: readonly Refusal[], now: Version, live: Version): string[] {
  const model = modelNear(now.models, refused[0]?.where.app.dir ?? "");
  const names = refused.flatMap(({ question }) => fieldsNamedIn(question)).map(({ name }) => name);
  const isNew = (path: string): boolean => now.files.read(path) !== live.files.read(path);
  return model ? now.definitions(model).toRunFor(onlyOnce(names), isNew) : [];
}

export function failuresBetween(now: Version, live: Version, engine: Engine): Failures {
  const askedOf =
    ({ definitions }: Version) =>
    (question: Question, model: DataModel): Fault[] =>
      faultsOf(question, { engine, model, definitions: definitions(model) });
  const homes = homesOf(live, now);
  const keyOf = keyIn(homes);
  const failing = refusals(now, now, askedOf(now));
  const fails = new Set(failing.map(({ question }) => question));
  const lost = refusals(now, now, lostFor(now, live)).filter(
    ({ question }) => !fails.has(question)
  );
  const after = [...failing, ...lost];
  const before = refusals(live, live, askedOf(live));
  const isAfter = new Set(after.map(keyOf));
  const isBefore = new Set(before.map(keyOf));
  const refused = new Set(after.map(({ question }) => question));
  const early = refusals(now, live, askedOf(live)).filter(
    // What fails with the new data model as well does not wait for it.
    (each) => !isBefore.has(keyOf(each)) && !refused.has(each.question)
  );
  // A build goes live after the data model does, and until then the old one asks what it always asked.
  const still = refusals(live, now, askedOf(now)).filter(
    (each) =>
      !isBefore.has(keyOf(each)) && !isAfter.has(keyOf(each)) && homes.has(each.where.app.dir)
  );
  const isEarly = new Set(early.map(({ question }) => question));
  const late = refusals(now, now, unfilledFor(now, live)).filter(
    ({ question }) => !refused.has(question) && !isEarly.has(question)
  );
  const withSql = (own: readonly Refusal[]): Early[] => {
    const byApp = together(own, ({ where }) => where.app.dir);
    const behind = ({ app }: Where): string[] => newSqlBehind(byApp.get(app.dir) ?? [], now, live);
    return listed(own).map((fault) => ({ ...fault, runFirst: onlyOnce(fault.at.flatMap(behind)) }));
  };
  const [fresh, already] = [false, true].map((isOld) =>
    listed(after.filter((each) => isBefore.has(keyOf(each)) === isOld)).map((fault) => ({
      ...fault,
      already: isOld
    }))
  );
  return {
    willFail: [...(fresh ?? []), ...(already ?? [])],
    unfilled: withSql(late),
    waiting: withSql(early),
    stillAsked: listed(still),
    repaired: listed(before.filter((each) => !isAfter.has(keyOf(each))))
  };
}
