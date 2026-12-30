/** Where something stands in a YAML file: only looked up for what is shown. */

import { isMap, isNode, isScalar, isSeq, LineCounter, parseDocument, type Scalar } from "yaml";
import type { SourceFiles } from "../run/resolve.js";

/** A step into the file: a key, or the entry of a list by its place or its `name`. */
export type Step = string | number | { named: string };

export interface Lines {
  /** The line that `steps` lead to; the last one that could be followed. */
  at(...steps: Step[]): number;
  /** The line of a text that `steps` lead to, `place` characters into it. */
  inText(place: number, ...steps: Step[]): number;
}

/** What a step leads to from `node`, and where in the text that starts. */
function stepFrom(node: unknown, step: Step): { node: unknown; start?: number } | undefined {
  if (typeof step === "string") {
    const pair = isMap(node)
      ? node.items.find(({ key }) => isScalar(key) && key.value === step)
      : undefined;
    return pair && { node: pair.value, start: (pair.key as Scalar).range?.[0] };
  }
  const isMeant = (each: unknown, at: number): boolean =>
    typeof step === "number" ? at === step : isMap(each) && each.get("name") === step.named;
  const entry = isSeq(node) ? node.items.find(isMeant) : undefined;
  return isNode(entry) ? { node: entry, start: entry.range?.[0] } : undefined;
}

export function linesOf(source: string): Lines {
  const counter = new LineCounter();
  const document = parseDocument(source, { lineCounter: counter });
  const lineOf = (offset: number): number => counter.linePos(offset).line;

  const follow = (steps: readonly Step[]): { line: number; node?: unknown } => {
    let node: unknown = document.contents;
    let line = 1;
    for (const step of steps) {
      const next = stepFrom(node, step);
      if (!next) break;
      if (next.start !== undefined) line = lineOf(next.start);
      node = next.node;
    }
    return { line, node };
  };

  return {
    at: (...steps) => follow(steps).line,
    inText: (place, ...steps) => {
      const { line, node } = follow(steps);
      if (!isScalar(node) || typeof node.value !== "string" || !node.range) return line;
      const isBlock = node.type === "BLOCK_LITERAL" || node.type === "BLOCK_FOLDED";
      // A block starts on the line below its key; its lines are the text's own.
      const first = isBlock ? line + 1 : lineOf(node.range[0]);
      return first + (node.value.slice(0, place).split("\n").length - 1);
    }
  };
}

/** The lines of every file of a version, each looked through once. */
export function linesIn(files: SourceFiles): (path: string) => Lines {
  const known = new Map<string, Lines>();
  return (path) => {
    const lines = known.get(path) ?? linesOf(files.read(path) ?? "");
    known.set(path, lines);
    return lines;
  };
}
