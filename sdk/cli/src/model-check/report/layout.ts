/** How lines of the report are laid out at a terminal. */

import { out, terminalWidth } from "../../ui/tty.js";
import { some } from "../check/words.js";

/** Wider than this, the eye loses the line. */
const WIDEST = 118;

const width = (): number => Math.min(terminalWidth(), WIDEST);

/**
 * Breaks a text between words, but for those of code. What follows the first
 * line stands under `indent` and two more.
 */
export function wrapped(text: string, indent: string): string[] {
  const lines: string[] = [];
  let line = indent;
  for (const word of text.match(/(?:`[^`]*`|\S)+/g) ?? []) {
    if (line.trim() !== "" && line.length + word.length + 1 > width()) {
      lines.push(line);
      line = `${indent}  `;
    }
    line += line.trim() === "" ? word : ` ${word}`;
  }
  return [...lines, line];
}

/** `left` and `right` on one line when they fit, the second one below when not. */
export function beside(left: string, right: string, how = out.bold): string[] {
  const room = width() - 2 - left.length - right.length;
  if (room < 2) return [...wrapped(left, "  ").map(how), `  ${out.dim(right)}`];
  return [`  ${how(left)}${" ".repeat(room)}${out.dim(right)}`];
}

/** A heading and what stands under it; nothing when that is nothing. */
export const section = (title: string, items: readonly string[][]): string[] =>
  items.length === 0
    ? []
    : ["", title, ...items.flatMap((item, at) => (at > 0 ? ["", ...item] : item))];

export const code = (name: string): string => `\`${name}\``;

export const atLine = ({ path, line }: { path: string; line?: number }): string =>
  line ? `${path}:${line}` : path;

/** `App · Screen, Other screen` */
export const labelOf = (app: string, screens: readonly string[]): string =>
  screens.length > 0 ? `${app} · ${some(screens)}` : app;
