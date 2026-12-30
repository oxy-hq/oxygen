/** Every question one app asks the data model, read from its source. */

import type { Module, Modules } from "../run/modules.js";
import type { SourceFiles } from "../run/resolve.js";
import { lineOf } from "../source.js";
import type { AppFiles } from "./apps.js";
import { Callers } from "./callers.js";
import { Follower } from "./follow.js";
import { Names } from "./names.js";
import { placesIn } from "./places.js";
import type { Question } from "./question.js";
import { screensOf } from "./screens.js";
import { maySend, sendingIn } from "./sent.js";

/** Where in an app a question is asked. */
export interface Spot {
  path: string;
  line: number;
  /** The screens it belongs to, in words; none when it is the app as a whole. */
  screens: string[];
}

export interface AskedAt {
  spot: Spot;
  questions: Question[];
  /** Some of what it asks could not be told from the source. */
  partly: boolean;
}

export interface AppReading {
  app: AppFiles;
  /** The places that ask, in the order of the files. */
  asked: AskedAt[];
  /** Files that could not be read at all. */
  unread: string[];
  /** Sources that ask for something, and that no import was found to lead to. */
  unreached: string[];
  /** How many SQL texts it writes itself. */
  sqlTexts: number;
}

/** An app without any of these does not name the data model's address: it asks nothing. */
const ADDRESS =
  /semantic-query|["'`/]semantic["'`]|SemanticQuery\b|\bsemantic\s*\??\.\s*query|semantic\/cohort|PeerCohortClient|\bpeerCohort\b/;
const SQL = /(["'`])\s*(?:select|with)\b(?:(?!\1)[\s\S])*?\bfrom\b/gi;

export function readApp(app: AppFiles, files: SourceFiles, modules: Modules): AppReading {
  const read = (path: string): string => files.read(path) ?? "";
  const load = (path: string): Module | undefined => modules.load(path);
  const all = [...app.paths, ...app.aside];
  const names = new Names(all.map(read));
  const callers = new Callers(app.paths, names, read, load);
  const aside = new Callers(app.aside, names, read, load);
  const follower = new Follower(modules.machine, callers, aside);
  const asks = all.some((path) => ADDRESS.test(read(path)));
  const sending = asks ? sendingIn(names) : [];
  for (const path of asks ? all : []) {
    const words = new Set(read(path).match(/[\w$]+/g));
    const module = sending.some((name) => words.has(name)) ? load(path) : undefined;
    const places = module && placesIn(module);
    for (const place of sending.flatMap((name) => places?.get(name) ?? [])) {
      if (maySend(place)) follower.follow(place);
    }
  }
  const asked = follower.found().map(({ place, questions, partly }) => {
    const { module, node } = place;
    const spot = { path: module.path, line: lineOf(node), screens: screensOf(place, callers) };
    return { spot, questions, partly };
  });
  return {
    app,
    asked: asked.sort(bySpot),
    unread: app.paths.filter((path) => modules.unread.has(path)),
    unreached: app.aside.filter((path) => follower.unreached.has(path) || ADDRESS.test(read(path))),
    sqlTexts: app.paths.reduce((sum, path) => sum + (read(path).match(SQL)?.length ?? 0), 0)
  };
}

const bySpot = ({ spot: a }: AskedAt, { spot: b }: AskedAt): number =>
  a.path === b.path ? a.line - b.line : a.path < b.path ? -1 : 1;
