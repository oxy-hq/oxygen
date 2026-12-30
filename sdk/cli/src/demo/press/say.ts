/** What `oxyc demo --press` says: what does not work, what is no fault of the app, and what was left out. */

import { many } from "../../compare/say.js";
import type { LocalApp } from "../../local-app/app.js";
import { describeLintIssue, lintAppFunctions } from "../../publish/function-lint.js";
import { out } from "../../ui/tty.js";
import type { Found } from "./again.js";
import type { Pressed } from "./index.js";

/** What `oxyc publish` refuses in the code of an app's functions, in its own words. */
export function refusedByPublish({ dir, manifest }: LocalApp): Found[] {
  const { issues } = lintAppFunctions(dir, manifest as unknown as Record<string, unknown>);
  const errors = issues.filter(({ level }) => level === "error");
  const place = "`oxyc publish` refuses it";
  return errors.map((issue) => ({ place, way: [], what: describeLintIssue(issue) }));
}

/** So many that are told for the same reason. `--json` has the others. */
const MOST = 8;

/** `/orders › Edit › Quantity = 12 › Save`, which is all it takes to see it. */
export const wayTo = ({ place, way }: Found): string => [place, ...way].join(" › ");

const linesOf =
  (mark: string) =>
  (one: Found): string[] => [
    `  ${mark} ${wayTo(one)}`,
    `      ${one.what}`,
    ...(one.picture ? [out.dim(`      picture  ${one.picture}`)] : [])
  ];

const noteLines = (of: Found[]): string[] => [
  `${of[0]?.why}, ${of.length} ×`,
  ...of.slice(0, MOST).map((one) => `  ${wayTo(one)}${one.what ? `: ${one.what}` : ""}`),
  ...(of.length > MOST ? [`  and ${of.length - MOST} more: --json has them all`] : [])
];

/** All of it for a person: what does not work first, and what was left out last. */
export function pressLines(name: string, pressed: Pressed): string[] {
  const { presses, screens, seconds, isKnown, faults, doubts, notes } = pressed;
  const count = faults.length;
  const some =
    doubts.length > 0 ? `and found ${doubts.length} to look at` : "and found nothing broken";
  const nothing = isKnown ? some : "which says nothing of the app";
  const found = count ? `and found ${count} that ${count > 1 ? "do" : "does"} not work` : nothing;
  const work = `${many(presses, "thing")} on ${many(screens, "screen")} in ${seconds} s`;
  const whys = [...new Set(notes.map(({ why }) => why))];
  return [
    `${out.bold(name)} on made-up data: pressed ${work}, ${found}`,
    ...faults.flatMap(linesOf(out.red("✗"))),
    ...(doubts.length > 0 ? ["to look at, as only a person can tell whether it is wrong:"] : []),
    ...doubts.flatMap(linesOf(out.yellow("?"))),
    ...whys.flatMap((why) => noteLines(notes.filter((one) => one.why === why))).map(out.dim)
  ];
}
