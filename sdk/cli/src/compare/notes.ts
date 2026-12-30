/** What the numbers cannot say, and a reader has to know to read them rightly. */

import { realpathSync } from "node:fs";
import { basename, join, relative } from "node:path";
import { troubleIn } from "../demo/troubles.js";
import type { DataCall } from "../local-app/calls.js";
import { git, namesIn } from "../model-check/repository.js";
import { repoRoot } from "../util/git.js";
import { hasWords, readingOf } from "./reading.js";
import { brokenLine, cut, many, quoted, some } from "./say.js";
import type { Both } from "./shapes.js";
import { newStops } from "./summary.js";
import type { Told } from "./told.js";
import type { VersionPair } from "./versions.js";
import type { Walk } from "./walk.js";

/** So many things are named in one note. */
const NAMED = 4;
/** A reason is quoted up to here, and what is on the page up to there. */
const LONGEST_REASON = 160;
const LONGEST_NAME = 40;

const CODE = /\.(?:[cm]?[jt]sx?|vue|svelte)$/;
const TEST = /\.(?:test|spec)\.|(?:^|\/)(?:__tests__|tests?)\//;
const VIEW = /(?<!\.test)\.view\.yml$/;

/** The files that are not the same in both versions, from the root of the repository. */
export function changedFiles(root: string, { before, after }: VersionPair): string[] {
  const changed = ["diff", "--name-only", "-z", before.commit];
  if (after.commit !== null) return namesIn(git(root, [...changed, after.commit]));
  // A new file that git does not know yet is part of the folder as it is.
  const unknown = git(root, ["ls-files", "-z", "--others", "--exclude-standard"]);
  return namesIn(git(root, changed), unknown);
}

/** What changed is seen where somebody looked and the made-up data has a case for it, and never in a view's own SQL. */
function changedUnseen(dir: string, versions: VersionPair, walk: Walk): string[] {
  const root = repoRoot(dir) ?? dir;
  const files = changedFiles(root, versions);
  const app = join(relative(root, realpathSync(dir)), "/");
  const isOwn = (file: string): boolean => app === "/" || file.startsWith(app);
  const code = files.filter((file) => isOwn(file) && CODE.test(file) && !TEST.test(file));
  const views = files.filter((file) => VIEW.test(file)).map((file) => basename(file));
  const why = notOpened(walk) ? "see what was not opened" : "this made-up data has no case for it";
  return [
    hasChanged(walk) || code.length === 0
      ? ""
      : `${some(code, NAMED)} changed and no number did: if one was meant to, ${why} (which row comes first, places and colours are not compared)`,
    views.length === 0
      ? ""
      : `the data model changed too, in ${some(views, NAMED)}: what a view's own SQL does now is not seen here, run \`oxyc model check\``
  ];
}

/** Whom a question is put to: a topic of the data model, a table, a function. */
function whom({ kind, name, body }: DataCall): string {
  const { topic, sql } = (body ?? {}) as Record<string, unknown>;
  if (kind === "function") return `the function ${name}`;
  if (typeof topic === "string") return topic;
  const table = typeof sql === "string" ? /\bfrom\s+([\w."]+)/i.exec(sql)?.[1] : undefined;
  return table ? `SQL on ${table.replaceAll('"', "")}` : name;
}

/** Which page asks first is chance, and the same two versions are said the same of each time. */
const names = (calls: DataCall[]): string => some([...new Set(calls.map(whom))].sort(), NAMED);

/** What `who` got no answer from, and why; empty when there is no such thing. */
function inVain({ answers }: Told, who: string, sides: Both<boolean>, end = ""): string {
  const those = answers.inVain().filter(({ by }) => by[0] === sides[0] && by[1] === sides[1]);
  if (those.length === 0) return "";
  const why = those.map((one) => troubleIn(one)).find(Boolean);
  const reason = why ? ` (${cut(why, LONGEST_REASON)})` : "";
  return `${who} got no answer from ${names(those.map(({ call }) => call))}${end}${reason}`;
}

/** The screens that only the new version's code stops at. */
export const brokenIn = ({ screens, alone }: Walk): string[] => [
  ...screens.filter((screen) => newStops(screen).length > 0).map(({ label }) => label),
  ...alone.filter(({ version, stops }) => version === 1 && stops.length > 0).map((x) => x.label)
];

/** Its own functions are not there at all, in either version. */
const isIdle = (gap: string): boolean => /\bfunctions do not run\b/.test(gap);

/** What a reader has to know before all else: what follows may say nothing of the change. */
export function aboveAll(told: Told, walk: Walk): string[] {
  const [broken, left] = [brokenIn(walk), leftBy(told, walk)];
  return [
    broken.length > 0 ? brokenLine(broken) : "",
    ...told.gaps().filter(isIdle),
    inVain(told, "only the new version", [false, true]),
    left.length > 0
      ? `the two versions ask different sources (only the old one asks ${some(left, NAMED)}): what follows compares made-up rows with other made-up rows`
      : ""
  ].filter((line) => line !== "");
}

const hasMoved = ({ screens }: Walk): boolean =>
  screens.some(({ found }) => found.some(({ kind, way }) => kind === "number" && way !== "same"));

/** Whether a number is another one, or in one version only: by itself, in a row, or on a screen. */
const hasChanged = ({ screens, alone }: Walk): boolean =>
  alone.length > 0 ||
  screens.some(({ found }) =>
    found.some(
      ({ kind, way, before, after }) =>
        way !== "same" && (kind !== "words" || readingOf(before || after).values.length > 0)
    )
  );

/** What the old version asks and the new one does not, when a number moved: it may be another one, from elsewhere. */
export function leftBy({ answers }: Told, walk: Walk): string[] {
  const [old, now] = answers.asked().map((calls) => new Set(calls.map(whom)));
  return hasMoved(walk) ? [...(old ?? [])].filter((source) => !now?.has(source)).sort() : [];
}

/** What the two versions were not told alike, or not told at all. */
function answersApart(told: Told): string[] {
  const { answers, otherCode } = told;
  const [gone, came] = answers.askedByOne();
  const all = answers.asked().flatMap((calls) => [...new Set(calls.map(whom))]);
  const askedBy = (versions: number) =>
    otherCode.filter((fn) => all.filter((one) => one === `the function ${fn}`).length === versions);
  const [ran, idle] = [some(askedBy(2), NAMED), some(askedBy(0), NAMED)];
  const asked = (who: string, calls: DataCall[]) =>
    calls.length === 0
      ? ""
      : `only ${who} asks this of ${names(calls)}: a number made from it has nothing to be compared with`;
  return [
    inVain(told, "both versions", [true, true], ", so what shows it is not compared"),
    inVain(told, "only the old version", [true, false]),
    asked("the new version", came),
    asked("the old version", gone),
    ran && `each version ran its own ${ran}, on the same data: that code changed`,
    idle && `no screen asked for ${idle}: that code changed and was not run`
  ];
}

type Count = [where: string, count: number];

/** `189 more screens like invoices/…, items/…`: how many in all, and where the most of them are. */
function inAll(noun: string, at: string, counts: Count[]): string {
  const those = counts.filter(([, count]) => count > 0).sort(([, a], [, b]) => b - a);
  const sum = those.reduce((all, [, count]) => all + count, 0);
  const places = those.map(([where]) => where);
  return sum > 0 ? `${many(sum, noun)} ${at} ${some(places, NAMED)}` : "";
}

/** What nobody looked at: a press on each row of a long list would take minutes. */
function notOpened({ screens, leftOut }: Walk): string {
  const more = leftOut.map(({ like, count }): Count => [like, count]);
  const views = screens.map(({ label, unseen }): Count => [label, unseen]);
  const parts = screens.map(({ label, folded }): Count => [label, folded]);
  const mixed = screens.filter(({ isMixed }) => isMixed).map(({ label }) => label);
  const left = [
    inAll("more screen", "like", more),
    inAll("view", "of", views),
    inAll("part", "behind a fold, a menu, a row, a list or a next page of", parts),
    mixed.length > 0 ? `what two tabs or lists show together on ${some(mixed, NAMED)}` : ""
  ].filter((one) => one !== "");
  return left.length > 0 ? `not opened: ${left.join("; ")}` : "";
}

export function notesOn(dir: string, versions: VersionPair, told: Told, walk: Walk): string[] {
  const gaps = told.gaps().filter((gap) => !isIdle(gap));
  const places = [...walk.moved].filter(([text]) => hasWords(text));
  return [
    ...changedUnseen(dir, versions, walk),
    ...answersApart(told),
    ...walk.alone.flatMap(({ label, stops }) =>
      stops.map((stop) => `${label} stops with: ${stop}`)
    ),
    ...[...new Set(places.map(([, where]) => where))].map((place) => {
      const those = places.filter(([, where]) => where === place);
      const texts = those.map(([text]) => quoted(cut(text, LONGEST_NAME)));
      return `in both versions, but ${place}: ${some(texts, NAMED)}`;
    }),
    notOpened(walk),
    gaps.length > 0
      ? `made-up data: ${some(gaps, 2)}${gaps.length > 2 ? ", `oxyc demo` lists them" : ""}`
      : ""
  ].filter((note) => note !== "");
}
