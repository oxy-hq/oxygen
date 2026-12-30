/** What fails, what must be shipped first, and which numbers changed, in words. */

import { out } from "../../ui/tty.js";
import type { Changed } from "../check/changes.js";
import type { ModelCheck, RefusedFor } from "../check/check-model.js";
import type { Early, Failing, Where } from "../check/failures.js";
import { count, fieldOf, onlyOnce, partsOf, some, together, viewOf } from "../check/words.js";
import type { Said } from "../sql/differences.js";
import { atLine, beside, code, labelOf, wrapped } from "./layout.js";

const MOST_PLACES = 3;
const MOST_DIFFERENCES = 2;

/** `a.x`, `y` and 2 more: fields of one view name it once. */
function namesOf(asked: readonly string[]): string {
  const view = viewOf(asked[0] ?? "");
  const isShared = view !== "" && asked.every((name) => viewOf(name) === view);
  return some(asked.map((name, at) => code(isShared && at > 0 ? fieldOf(name) : name)));
}

function askedOf({ about, asked }: Pick<Failing, "about" | "asked">): string {
  if (about === "field") return `asks for ${namesOf(asked)}`;
  return `asks the ${about}${asked.length > 1 ? "s" : ""} ${namesOf(asked)}`;
}

/** Something that will fail: where it is asked, what is wrong with it, and where. */
export function failing({ at, meant, file, why, ...fault }: Failing): string[] {
  const shown = at.length <= MOST_PLACES + 1 ? at : at.slice(0, MOST_PLACES);
  const rest = at.length - shown.length;
  return [
    ...shown.flatMap((where) => beside(labelOf(where.app.name, where.screens), atLine(where))),
    ...(rest > 0 ? [out.dim(`  and ${count(rest, "more place")}`)] : []),
    ...wrapped(`${askedOf(fault)}: ${why}`, "    "),
    ...(meant ? [`    did you mean ${code(meant)}?`] : []),
    ...(file ? [out.dim(`    ${atLine(file)}`)] : [])
  ];
}

/** What only the build that is live asks for: it goes on doing so until the new one takes its place. */
export const stillAsked = (fault: Failing, against: string): string[] => [
  ...failing({ ...fault, why: fault.why.replace(/^(?:there is )?no such .*/, "$& any more") }),
  ...wrapped(`keep it in the data model until then: the build of ${against} asks for it`, "    ")
];

/** Something for which the platform takes nothing of the data model, and who asks for it. */
export const refusing = (file: RefusedFor): string[] => [
  `  ${atLine(file)}`,
  ...wrapped(file.why, "    "),
  ...[...together(file.at, ({ app }) => app.dir).values()].flatMap((at) => {
    const screens = onlyOnce(at.flatMap((where) => where.screens));
    return wrapped(`→ asked by ${labelOf(at[0]?.app.name ?? "", screens)}`, "    ");
  })
];

/** What was so before this branch is no news: only what is asked for, and where. */
export const known = ({ at: [place], ...fault }: Failing): string[] =>
  beside(askedOf(fault), place ? atLine(place) : "", out.dim);

/** In as few lines as it takes: what is no fault any more. */
export function inBrief(fault: Failing): string[] {
  const apps = onlyOnce(fault.at.map(({ app }) => app.name));
  const place = fault.file ?? fault.at[0];
  return [
    ...wrapped(`${some(apps)} ${askedOf(fault)}: ${fault.why}`, "  "),
    ...(place ? [`    ${atLine(place)}`] : [])
  ].map(out.dim);
}

/** `a.sql, then b.sql` */
const runFirst = (said: string, files: readonly string[]): string[] =>
  files.length > 0 ? wrapped(`${said} ${files.join(", then ")}`, "    ") : [];

/** App by app, what it asks for that is right only when something else has happened. */
function early(
  faults: readonly Early[],
  run: string,
  whyOf: (fault: Early, isOne: boolean) => string
): string[][] {
  const byApp = together(
    faults.flatMap((fault) => fault.at.map((where) => ({ fault, where }))),
    ({ where }) => where.app.dir
  );
  return [...byApp.values()].map((own) => {
    const [place = "", ...others] = onlyOnce(own.map(({ where }) => atLine(where)));
    const more = others.length > 0 ? ` and ${count(others.length, "more place")}` : "";
    const screens = onlyOnce(own.flatMap(({ where }) => where.screens));
    const files = onlyOnce(own.flatMap(({ fault }) => fault.runFirst));
    return [
      ...beside(labelOf(own[0]?.where.app.name ?? "", screens), `${place}${more}`),
      ...[...together(own, ({ fault }) => fault.about)].flatMap(([about, all]) => {
        const asked = onlyOnce(all.flatMap(({ fault }) => fault.asked));
        const why = all[0] ? whyOf(all[0].fault, asked.length === 1) : "";
        return wrapped(`${askedOf({ about, asked })}: ${why}`, "    ");
      }),
      ...runFirst(run, files)
    ];
  });
}

export const waiting = (faults: readonly Early[]): string[][] =>
  early(faults, "then run", (_, isOne) => `only this branch has ${isOne ? "it" : "them"}`);

export const unfilled = (faults: readonly Early[]): string[][] =>
  early(faults, "run", ({ why }) => why);

/** What is not written as before, the way a diff says it. */
function diffOf({ where, now, was }: Said): string[] {
  const pad = " ".repeat(where.length + 2);
  const lines = [
    ...(was === undefined ? [] : [out.red(`- ${was}`)]),
    ...(now === undefined ? [] : [out.green(`+ ${now}`)])
  ];
  return lines.map((line, at) => `    ${at === 0 ? `${where}  ` : pad}${line}`);
}

const UNTOUCHED = "not touched by this branch";

/** Who reads a changed number, those this branch does not touch first. */
function readersOf({ at }: Changed, { apps }: ModelCheck): string[] {
  const readers = [...together(at, ({ app }) => app.dir)].map(([dir, places]) => {
    const isUntouched = apps.some((app) => app.dir === dir && app.untouched);
    const fields = onlyOnce(places.flatMap((place) => place.fields.map(fieldOf)));
    const label = labelOf(places[0]?.app.name ?? "", onlyOnce(places.flatMap(partsOf)));
    return { isUntouched, fields, label };
  });
  return readers
    .sort((a, b) => Number(b.isUntouched) - Number(a.isUntouched))
    .flatMap(({ isUntouched, fields, label }) => {
      const reads = readers.length > 1 ? [`reads ${some(fields)}`] : [];
      const facts = [...(isUntouched ? [UNTOUCHED] : []), ...reads].join(", ");
      const lines = wrapped(`→ ${label}${facts ? `: ${facts}` : ""}`, "    ");
      return lines.map((line) => line.replace(UNTOUCHED, out.yellow(UNTOUCHED)));
    });
}

export function changed(change: Changed, check: ModelCheck): string[] {
  const { why, fields, runAgain } = change;
  const [first] = why;
  const files = onlyOnce(why.slice(MOST_DIFFERENCES).map(({ path }) => path));
  return [
    ...beside(some(onlyOnce(fields.map(fieldOf))), first ? atLine(first) : ""),
    ...(first ? [] : ["    the words are as before, but not what they stand for"]),
    ...why.slice(0, MOST_DIFFERENCES).flatMap(diffOf),
    ...(files.length > 0 ? wrapped(`and more in ${some(files, 2)}`, "    ").map(out.dim) : []),
    ...readersOf(change, check),
    ...runFirst(`shows once ${runAgain.length > 1 ? "these have" : "this has"} run:`, runAgain).map(
      out.dim
    )
  ];
}

/** Places that ask for something, by the app and the screens they belong to. */
export const placeOf = ({ app, screens, ...at }: Where): string =>
  `  ${labelOf(app.name, screens)}  ${atLine(at)}`;
