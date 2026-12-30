/** The days the amount of a row covers: its own day, its month, the last thirty. */

import { type Amount, USUAL_SPAN } from "./amounts.js";
import { periodOf } from "./calendar.js";
import { everyOfRow, type Making } from "./making.js";

/** The first and the last day a row's amount covers. */
export type Window = (row: number) => [first: number, last: number];

/** The rows cover the stretch of time that a column names, such as `last_30` and `prior_30`. */
function byStretch({ level }: Amount, { shape, keys, everywhere }: Making): Window | undefined {
  const covers = shape.kinds?.covers;
  const kind = keys.kind;
  if (!covers || !kind || level) return undefined;
  const { today } = everywhere.calendar;
  return (row) => {
    const [from, to] = covers[kind[row] as number] as [number, number];
    return [today - from, today - to];
  };
}

/** Rows with a day of their own cover that day, or the week or the month it stands for. */
function byDay({ level, days: span, back }: Amount, making: Making): Window {
  const { today } = making.everywhere.calendar;
  const every = everyOfRow(making);
  const days = making.keys.days as Int32Array;
  return (row) => {
    let [first, last] = periodOf(days[row] as number, every(row));
    // The day before a day, and the month before a month.
    if (back === "before" && !span) [first, last] = periodOf(first - 1, every(row));
    const until = Math.min(last, today);
    if (level) return [until, until];
    return span ? [until - span + 1, until] : [first, until];
  };
}

/** The days the `amount` of each row covers. */
export function windowOf(amount: Amount, making: Making, ofRecords: boolean): Window {
  const { level, days: span, back } = amount;
  const { today, since } = making.everywhere.calendar;
  const dated = making.keys.days !== undefined && !making.keys.made;
  // An order counts whatever its day, unless the column says how far back it looks.
  if (ofRecords && !span) return () => [since, today];
  const plain: Window = level
    ? () => [today, today]
    : () => [today - (span ?? USUAL_SPAN) + 1, today];
  const window = byStretch(amount, making) ?? (dated ? byDay(amount, making) : plain);
  if (!back || (back === "before" && dated && !span)) return window;
  const days = back === "before" ? (span ?? USUAL_SPAN) : back;
  return (row) => {
    const [first, last] = window(row);
    return [first - days, last - days];
  };
}
