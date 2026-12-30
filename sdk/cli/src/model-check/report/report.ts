/** The check in words, for a person at a terminal. */

import { posix } from "node:path";
import { out } from "../../ui/tty.js";
import { breaksSomething, type ModelCheck } from "../check/check-model.js";
import { count, some } from "../check/words.js";
import {
  changed,
  failing,
  inBrief,
  known,
  placeOf,
  refusing,
  stillAsked,
  unfilled,
  waiting
} from "./faults.js";
import { atLine, code, section, wrapped } from "./layout.js";

/** What differs of the data model. */
function differenceIn({ files, isEmpty, isFirst }: ModelCheck): string {
  if (isEmpty) return "no data model any more";
  if (isFirst) return "a first data model";
  const parts = [
    ...(files.views.length > 0 ? [count(files.views.length, "view")] : []),
    ...(files.topics.length > 0 ? [count(files.topics.length, "topic")] : []),
    ...(files.sql.length > 0 ? [count(files.sql.length, "SQL file")] : []),
    ...files.config.map((path) => posix.basename(path))
  ];
  return parts.length > 0
    ? `${parts.join(", ").replace(/, ([^,]*)$/, " and $1")} changed`
    : "the same data model";
}

/** What was compared, and how much of it there is. */
function headOf(check: ModelCheck): string[] {
  const { against, apps, others, seconds } = check;
  const questions = apps.reduce((sum, app) => sum + app.questions, 0);
  const all = count(apps.length + others.length, "app");
  const who = others.length > 0 ? `${apps.length} of ${all}` : all;
  const asks = `${who} ${apps.length === 1 ? "asks" : "ask"} ${count(questions, "question")}`;
  const what = differenceIn(check);
  return [
    `This branch against ${against}: ${what}, ${asks} ${out.dim(`(${seconds.toFixed(1)} s)`)}`,
    ...ageOf(check).map(out.dim)
  ];
}

const DAY = 86_400_000;

const NO_START =
  "this clone does not hold the commit your branch began at, so what others merged since counts as yours; `git fetch --unshallow` brings the rest";

/** How the two versions stand to each other, and to what is live by now. */
function ageOf({ against, start, behind, clashes, fetched }: ModelCheck): string[] {
  const days = fetched ? Math.floor((Date.now() - Date.parse(fetched)) / DAY) : 0;
  const lines = `your side is taken where git cannot merge the two: ${some(clashes)}`;
  return [
    ...(start === undefined ? wrapped(NO_START, "") : []),
    ...(against.startsWith("origin/") && days > 0
      ? [`${against} is as it was ${count(days, "day")} ago; \`git fetch\` brings what is live now`]
      : []),
    ...(behind > 0
      ? [`${count(behind, "newer commit")} on ${against} taken in; no merge was made`]
      : []),
    ...(clashes.length > 0 ? wrapped(lines, "") : [])
  ];
}

const NO_MODEL =
  "There is no data model here: no folder of this repository has a config.yml and semantics/.";

/** All that this branch does to a question or a number, the worst first. */
function findingsIn(check: ModelCheck): string[] {
  const { against, broken, willFail } = check;
  const isOld = ({ already }: { already: boolean }): boolean => already;
  const isNew = ({ already }: { already: boolean }): boolean => !already;
  const old = willFail.filter(isOld).flatMap(known);
  return [
    ...section(
      out.bold(out.red("The platform will refuse this data model, and keep the live one")),
      broken.filter(isNew).map(refusing)
    ),
    ...section(out.bold(out.red("Will fail")), willFail.filter(isNew).map(failing)),
    ...section(out.bold(out.red("Fails until new SQL has run")), unfilled(check.unfilled)),
    ...section(
      out.bold(out.red("Fails until the new build is live")),
      check.stillAsked.map((fault) => stillAsked(fault, against))
    ),
    ...section(out.bold(out.blue("Ship the data model first")), waiting(check.waiting)),
    ...section(
      out.bold(out.yellow("Reads a number you changed")),
      check.changed.map((change) => changed(change, check))
    ),
    ...section(out.bold(out.green("Fixed by this branch")), check.repaired.map(inBrief)),
    ...section(
      `The platform refuses the data model of ${against} already`,
      broken.filter(isOld).map(refusing)
    ),
    ...section(`Fails on ${against} already (\`--json\` says why)`, old.length > 0 ? [old] : [])
  ];
}

const MOST_JOINS = 3;
const FINE = "This branch breaks no question that an app asks the data model.";

/** What is as before, as far as that can be said: `others` when something above is not. */
function asBefore(check: ModelCheck, others: boolean): string[] {
  const { broken, changed: moved, onTrust, against, isFirst } = check;
  const forNow = [check.waiting, check.unfilled, check.stillAsked].flat();
  const isFine = !breaksSomething(check) && forNow.length === 0;
  // Nothing is known of the numbers in a view that cannot be read, or in what is gone or was not there.
  const isKnown =
    !isFirst && broken.length === 0 && !check.willFail.some(({ about }) => about === "database");
  const most = onTrust.length > MOST_JOINS + 1 ? MOST_JOINS : onTrust.length;
  const every = `In the data model, every ${others ? "other " : ""}number that an app asks for is worked out as before`;
  const joins = onTrust.length === 1 ? "this join finds" : "these joins find";
  return [
    ...(isFine ? [out.green(FINE)] : []),
    ...(isKnown && moved.length === 0 && onTrust.length === 0 ? [`${every}.`] : []),
    ...(isKnown && onTrust.length > 0
      ? [
          ...wrapped(`${every} if ${joins} one row at most:`, ""),
          ...onTrust.slice(0, most).map((join) => {
            const gone = join.isGone ? ` on ${against}, gone now` : "";
            return `  ${code(join.name)}  ${atLine(join)}${gone}`;
          }),
          ...(onTrust.length > most ? [`  and ${onTrust.length - most} more`] : [])
        ]
      : [])
  ];
}

/** What the check cannot speak for. */
function notRead(check: ModelCheck): string[] {
  const { partly, unread, unreached, apps, sqlTexts, unfollowed } = check;
  const many = partly.length + unread.length;
  const missed = `Not read, as no import was found that leads there: ${some(unreached)}`;
  const filling = `Not checked: SQL that fills tables, in files that this branch changes: ${some(unfollowed)}`;
  const texts =
    sqlTexts > 0 ? `${count(sqlTexts, "SQL text")} that the apps write themselves, ` : "";
  const rest = `Not checked: ${texts}what monitors, agents, automations, the metric tree and the world model ask, and the warehouse's own columns and types.`;
  return [
    ...(many + unreached.length === 0 && apps.length > 0
      ? [out.dim("Every question could be read.")]
      : []),
    ...(many > 0
      ? [
          `${count(many, "place")} could not be read in full, and may ask for more:`,
          ...partly.map(placeOf),
          ...unread.map((path) => `  ${path}`)
        ]
      : []),
    ...(unreached.length > 0 ? wrapped(missed, "") : []),
    ...(unfollowed.length > 0 ? wrapped(filling, "") : []),
    ...wrapped(rest, "").map(out.dim)
  ];
}

export function reportOf(check: ModelCheck): string {
  if (check.isEmpty && check.willFail.length === 0) return NO_MODEL;
  const findings = findingsIn(check);
  return [
    ...headOf(check),
    ...findings,
    "",
    ...(check.isEmpty ? [] : asBefore(check, findings.length > 0)),
    ...notRead(check)
  ].join("\n");
}
