/** What a person is told of a first use: before it begins, and in the terminal when it is over. */

import { wrap } from "../ui/render.js";
import { out } from "../ui/tty.js";
import type { FirstUse } from "./first-user.js";
import { nameOf, whereSeen } from "./points.js";

/** An app may carry its customer's own lists in its source. */
export const WHAT_IS_REAL =
  "The rows are made up; what the app's own code or the data model's samples hold is real, and goes to Claude and into the report as it is.";

/** What the runs said, when no second look held it against the pictures. */
export const NOT_CHECKED = "that the AI said, and nobody checked";

/** A run, and the second look, at list price: a little above what they cost on average. */
const RUN_USD = 1.05;
const SECOND_LOOK_USD = 0.5;

export const priced = (usd: number): string => `$${usd.toFixed(2)} at list price`;

export const whatItTakes = (runs: number): string =>
  `about 5 minutes and about ${priced(runs * RUN_USD + SECOND_LOOK_USD)}, out of your own Claude plan`;

/** `2 calls failed`; nothing when there are none. */
const many = (count: number, one: string, more: string): string =>
  count === 0 ? "" : `${count} ${one}${count === 1 ? "" : "s"} ${more}`;

export const gaveUp = ({ runs }: Pick<FirstUse, "runs">) =>
  runs.filter(({ account }) => !account.done);

/** What a person reads first, and what stands over the parts below it. Nothing is said twice. */
export function headingsOf({ runs, faults, points, unchecked }: FirstUse) {
  const [without, all] = [gaveUp({ runs }).length, runs.length];
  const not = without < all ? "not always" : "not";
  const who = all === 1 ? "the run" : `${without} of ${all} runs`;
  const notDone = without && `The job was ${not} done: ${who} gave up`;
  const broken = many(faults.length, "call", "failed in the app's own code");
  const look = unchecked ? NOT_CHECKED : "to look at before the customer does";
  const seen = many(points.length, "thing", look);
  const first = notDone || broken || seen || "Nothing stood in the way";
  const below = (heading: string): string => (heading === first ? "" : heading);
  return { first, broken: below(broken), points: below(seen) };
}

/** A line with a sign before it, over as many lines as the terminal needs, and where it is from. */
const entry = (sign: string, text: string, from: Array<string | undefined>): string =>
  [
    ...wrap(text).map((line, at) => `  ${at === 0 ? sign : " "}  ${line}`),
    out.dim(`     ${from.filter(Boolean).join(" · ")}`)
  ].join("\n");

/** What was found, and where to see it. */
export function summaryOf(use: FirstUse): string {
  const { faults, points, more, leftOut, dir } = use;
  const headings = headingsOf(use);
  const rest = [
    more.length && `${more.length} more`,
    leftOut.length && `${leftOut.length} left out, with the reason`
  ].filter(Boolean);
  const lines = [
    out.bold(headings.first),
    ...gaveUp(use).map(({ number, account }) => entry("·", account.result, [`run ${number}`])),
    headings.broken && out.bold(headings.broken),
    ...faults.map(({ what, file, seen }) => entry("✗", what, [file, ...seen.map(nameOf)])),
    headings.points && out.bold(headings.points),
    ...points.map((point, at) => entry(`${at + 1}`, point.title, whereSeen(point).map(nameOf))),
    rest.length && out.dim(`also in the report: ${rest.join(" and ")}`),
    `report  ${dir}/index.html`
  ];
  return lines.filter(Boolean).join("\n");
}
