/**
 * What the terminal shows while the runs work: one line for each, with the step
 * it is at and why, in the AI's own words.
 *
 * On a terminal the lines are written over. Anywhere else a run says one line
 * when it is over: a log with a hundred steps in it is not read.
 */

import * as log from "../ui/log.js";
import { err, stderrIsTty } from "../ui/tty.js";

export interface Live {
  /** Where run number `line` is, counted from 0. */
  at(line: number, words: string): void;
  /** How it ended. */
  over(line: number, words: string): void;
}

const UP = (lines: number) => `\u001b[${lines}A`;
const DOWN = (lines: number) => `\u001b[${lines}B`;
const CLEAR = "\r\u001b[2K";

export function liveLines(count: number): Live {
  if (process.env.OXYC_QUIET) return { at: () => undefined, over: () => undefined };
  if (!stderrIsTty()) return { at: () => undefined, over: (_, words) => log.info(`  ${words}`) };
  process.stderr.write("\n".repeat(count));
  const put = (line: number, words: string, style: (text: string) => string) => {
    // A line that is wider than the terminal would take two, and the next one would miss.
    const room = (process.stderr.columns ?? 80) - 3;
    const shown = words.length > room ? `${words.slice(0, room - 1)}…` : words;
    const up = count - line;
    process.stderr.write(`${UP(up)}${CLEAR}  ${style(shown)}${DOWN(up)}\r`);
  };
  return {
    at: (line, words) => put(line, words, err.dim),
    over: (line, words) => put(line, words, String)
  };
}
