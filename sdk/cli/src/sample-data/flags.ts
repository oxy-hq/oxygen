/** Columns that say yes or no, as `true` and `false` or as words such as `T` and `F`. */

import { periodOf } from "./calendar.js";
import { fraction } from "./chance.js";
import type { Column } from "./columns.js";
import { CHANGES, everyOfRow, type Maker, type Making, seeds, statesOf } from "./making.js";

/** What tells of something wrong is true for few rows, what tells of being in order for most. */
const SELDOM =
  /stale|inactive|delet|void|exclud|missing|error|late|short|blocked|cancel|suppress|dupl|discontinued|refund|behind|overdue|invalid|exempt|limited|substitut|un(resolved|matched|verified)|_test$/;
const MOSTLY =
  /found|loaded|active|enabled|approved|linked|mapped|passed|matched|resolved|verified|valid|taxable|^has_|^in_/;

/** Out of stock by degrees: only what is out somewhere is in danger, and only some of that is dark. */
const OUT: Array<[name: RegExp, share: number]> = [
  [/^dark$/, 0.012],
  [/danger/, 0.02],
  [/_out$/, 0.08]
];

export function booleanMaker(column: Column, making: Making): Maker<boolean> {
  const name = column.name.toLowerCase();
  const { days, made } = making.keys;
  // Only the day, or the month, that is not over yet is incomplete.
  if (/complete|closed|final/.test(name) && days && !made) {
    const every = everyOfRow(making);
    const { today } = making.everywhere.calendar;
    return (row) => periodOf(days[row] as number, every(row))[1] < today;
  }
  const state = statesOf(making);
  if (state && /^(is_)?open$/.test(name)) return (row) => state(row) !== "all";
  const out = OUT.find(([says]) => says.test(name))?.[1];
  const share = out ?? (SELDOM.test(name) ? 0.08 : MOSTLY.test(name) ? 0.93 : 0.55);
  const day = out !== undefined || CHANGES.test(name);
  const seed = seeds(making, column, out ? "out" : column.name, { day });
  return (row) => fraction(seed(row)) < share;
}

const PAIRS: Array<[yes: string, no: string]> = [
  ["T", "F"],
  ["Y", "N"],
  ["Yes", "No"],
  ["YES", "NO"],
  ["yes", "no"],
  ["true", "false"],
  ["True", "False"],
  ["1", "0"]
];

const SAYS_WHETHER = /^(is|has|was|can)_|_flag$|^is(inactive|active|deleted)$/;

/** The two words a text column has for yes and no; `undefined` when it holds something else. */
export function yesAndNo({ name, words, samples }: Column): [yes: string, no: string] | undefined {
  const shown = [...words, ...samples].filter(Boolean);
  const pair = PAIRS.find((one) => shown.length && shown.every((word) => one.includes(word)));
  if (pair) return pair;
  return !shown.length && SAYS_WHETHER.test(name.toLowerCase()) ? ["true", "false"] : undefined;
}

/** Whether a number column says yes or no, as 1 and 0. */
export const isFlag = ({ name }: Column): boolean => SAYS_WHETHER.test(name.toLowerCase());

/** `T` or `F` in each row. */
export function flagText(
  column: Column,
  making: Making,
  [yes, no]: [string, string]
): Maker<string> {
  const says = booleanMaker(column, making);
  return (row) => (says(row) ? yes : no);
}
