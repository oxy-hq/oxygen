/** What `oxyc compare` prints: each screen, the numbers that moved on it, then the rest. */

import { out } from "../ui/tty.js";
import type { Comparison } from "./compare.js";
import { changeLine, count, cut, many, moveOf, waysLine } from "./say.js";
import { type Change, isSame, type ScreenSummary, sameScreens } from "./summary.js";

const MOST_GROUPS = 8;
const MOST_LINES = 5;
const LONGEST_ROW = 26;
const LONGEST_NAME = 40;

/** The largest moves that fit in `width`, and how many more there are. */
function examples({ found }: Change, width: number): string {
  let line = "";
  let shown = 0;
  for (const one of found) {
    const where = one.where && `${cut(one.where, LONGEST_ROW)}  `;
    const next = `${shown === 0 ? "" : "    "}${where}${moveOf(one)}`;
    if (shown === 3 || (shown > 0 && line.length + next.length > width)) break;
    line += next;
    shown += 1;
  }
  const rest = found.length - shown;
  return rest > 0 ? `${line}${out.dim(`    +${count(rest)}`)}` : line;
}

/** At most so many of the lines, and how many more there are. */
const upTo = (most: number, lines: string[]): string[] =>
  lines.length <= most
    ? lines
    : [...lines.slice(0, most), out.dim(`  and ${count(lines.length - most)} more, in the report`)];

function numberLines(changes: Change[], width: number): string[] {
  const rows = changes.map((change) => ({
    name: cut(change.name, LONGEST_NAME),
    // One number on the whole screen: `1 of 1` says nothing its old and new do not.
    ways: change.compared === 1 ? "" : waysLine(change),
    change
  }));
  const shown = rows.slice(0, MOST_GROUPS);
  const nameWidth = Math.max(0, ...shown.map(({ name }) => name.length)) + 3;
  const waysWidth = Math.max(0, ...shown.map(({ ways }) => ways.length)) + 3;
  // Room is left for how many more there are.
  const room = width - nameWidth - waysWidth - 12;
  return rows.map(
    ({ name, ways, change }) =>
      `  ${out.bold(name.padEnd(nameWidth))}${ways.padEnd(waysWidth)}${examples(change, room)}`
  );
}

/** How many numbers did not move, for the last line of a screen. */
function sameNumbers({ numbers: { compared, same, alone }, changes }: ScreenSummary): string {
  // A page that was laid out anew says little about what a change did.
  const rest = alone > compared ? `, ${count(alone)} have nothing to compare with` : "";
  if (compared === 0) return `no number is on it in both versions${rest}`;
  // One that moved on a phone alone is no number of these.
  const none = changes.some(({ kind }) => kind === "number") ? "" : "no number moved: ";
  return `${none}${many(same, "number")} ${same === 1 ? "is" : "are"} the same${rest}`;
}

function screenLines(screen: ScreenSummary, width: number): string[] {
  const { label, changes, trouble } = screen;
  const numbers = changes.filter(({ kind }) => kind === "number");
  const others = changes.filter(({ kind }) => kind !== "number");
  const line = (text: string) => `  ${cut(text, width - 2)}`;
  return [
    out.bold(label),
    ...upTo(MOST_GROUPS, numberLines(numbers, width)),
    ...upTo(MOST_LINES, others.map(changeLine).map(line)),
    ...trouble.map((text) => out.red(line(text))),
    out.dim(`  ${sameNumbers(screen)}`),
    ""
  ];
}

/** How much differs, where the two versions do not show the same rows: none of it says what the change did. */
function inAll({ label, changes }: ScreenSummary): string {
  const all = changes.reduce((sum, { found }) => sum + found.length, 0);
  return `${out.bold(label)}: ${many(all, "thing")} not the same, in the report`;
}

/** The screens where nothing differs, with how much was compared. */
function sameLine([says, screens]: [string, ScreenSummary[]]): string {
  const all = screens.reduce((sum, { numbers }) => sum + numbers.compared, 0);
  return `${says}: ${screens.map(({ label }) => label).join(", ")} (${many(all, "number")})`;
}

export function terminalLines(comparison: Comparison, width: number): string[] {
  const { app, before, after, above, leftSources, screens, newScreens, goneScreens, notes } =
    comparison;
  return [
    `${out.bold(app)}: ${after.name}, against ${before.name}    ${out.dim("same made-up data for both")}`,
    ...above.map((line) => out.red(line)),
    "",
    ...screens
      .filter((screen) => !isSame(screen))
      .flatMap((one) => (leftSources.length > 0 ? inAll(one) : screenLines(one, width))),
    ...newScreens.map((label) => `${out.bold(label)} is a new screen`),
    ...goneScreens.map((label) => `${out.bold(label)} is gone`),
    ...sameScreens(screens).map(sameLine),
    ...notes.map((note) => `${out.yellow("note")}  ${note}`)
  ];
}
