/** What `oxyc demo` says: what is behind the pages, what is not, and how each screen opened. */

import { existsSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { many } from "../compare/say.js";
import type { LocalApp } from "../local-app/app.js";
import type { SampleData } from "../sample-data/index.js";
import { out } from "../ui/tty.js";
import type { Pictures, Screen } from "./shots.js";
import { listed } from "./troubles.js";

/** More than this is a list nobody reads before looking at the page. */
const MOST_GAPS = 5;

/** How many views the data model near `app` has. */
function viewsNear({ workspace }: LocalApp): number {
  const dir = workspace && join(workspace, "semantics");
  if (!dir || !existsSync(dir)) return 0;
  const files = readdirSync(dir, { recursive: true, encoding: "utf8" });
  return files.filter((file) => /\.view\.ya?ml$/.test(file)).length;
}

/** `data model views: 12, functions that run here: 3 of 4, own tables filled: 2 of 2`. */
export function whatIsBehind(app: LocalApp, { own }: SampleData): string {
  const functions = Object.keys(app.manifest.functions ?? {}).length;
  const filled = own.tables.filter(({ rows }) => rows > 0).length;
  return [
    `data model views: ${viewsNear(app) || "none near this app"}`,
    `functions that run here: ${own.functions.length} of ${functions}`,
    `own tables filled: ${filled} of ${own.tables.length}`
  ].join(", ");
}

/** What a person would take for checked, and what for a sample. */
export const NOT_TOLD_APART =
  "only what the app asks for is made up: what its own code and the data model's samples hold is real, " +
  "and a table or a column misspelt in SQL gets made-up rows too";

/** What could not be made up, a few lines of it. */
export function whatIsMissing(gaps: string[]): string[] {
  const shown = gaps.slice(0, MOST_GAPS).map((gap) => `could not be made up: ${gap}`);
  const left = gaps.length - shown.length;
  return left > 0 ? [...shown, `… and ${left} more like that`] : shown;
}

/** A line without what a call would have carried, in brackets, which is another thing each time. */
export const gistOf = (line: string): string => line.split(" (")[0] as string;

/**
 * A reason is written out the first time, and only named after that: a call
 * that every screen makes fails on every screen.
 */
export function onceInFull(reason: string, said: Set<string>, gist = reason): string {
  if (said.has(gist)) return `${gist.split(": ")[0]}, as before`;
  said.add(gist);
  return reason;
}

/** How a screen opened: a line for it, one for each thing that is wrong there, and what is new besides. */
export function screenLines({ path, problems, besides }: Screen, said: Set<string>): string[] {
  const all = new Map([...besides].map((line) => [gistOf(line), line]));
  const news = [...all].filter(([gist]) => !said.has(gist));
  return [
    `  ${problems.size > 0 ? out.red("✗") : out.green("✓")} ${path}`,
    ...[...problems].map((problem) => `      ${onceInFull(problem, said)}`),
    ...news.map(([gist, line]) => out.dim(`      · ${onceInFull(line, said, gist)}`))
  ];
}

/** So `oxyc compare` says it of the same count, but for the tabs, which it names by themselves. */
const BEHIND = " behind a tab, a menu, a fold, a row, a list or a next page";

/** What nobody looked at: screens beyond the most it opens, and what only a press shows. */
export function notOpened({ screens, left }: Pictures): string[] {
  const shut = screens.filter((one) => one.shut > 0).sort((a, b) => b.shut - a.shut);
  const parts = shut.map((one, i) => `${many(one.shut, "part")}${i ? "" : BEHIND} on ${one.path}`);
  return [
    ...(left ? [`${left} more it links to were not opened`] : []),
    ...(shut.length
      ? [`not opened: ${listed(parts)}. \`oxyc demo --press\` presses a few of each kind`]
      : [])
  ];
}
