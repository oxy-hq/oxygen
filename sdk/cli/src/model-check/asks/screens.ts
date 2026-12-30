/** What a person would call the part of an app that a question is asked in. */

import { type FunctionNode, isFunction, type Node, ownName } from "../source.js";
import type { Callers } from "./callers.js";
import { lastName, type Place } from "./places.js";

/** Components that are the whole app rather than a part of it. */
const WHOLE = /^(?:App|Root|Main|Shell|Layout)$/;

/** How many calls away from a component a question may stand. */
const FARTHEST = 6;

/** `StockTable` as words: "Stock table". */
export function inWords(name: string): string {
  const words = name.match(/[A-Z]+(?![a-z])|[A-Z]?[a-z]+|\d+/g) ?? [name];
  return words
    .map((word, index) => {
      if (word.length > 1 && word === word.toUpperCase()) return word;
      const small = word.toLowerCase();
      return index === 0 ? small.charAt(0).toUpperCase() + small.slice(1) : small;
    })
    .join(" ");
}

function nameOf(around: readonly Node[], at: number): string {
  const outwards = around.slice(0, at).reverse();
  const holder = outwards.find(({ type }) => type !== "CallExpression");
  const given = holder?.type === "VariableDeclarator" ? lastName(holder.id) : undefined;
  return ownName(around[at] as FunctionNode) ?? given ?? "";
}

/**
 * The components a place belongs to: the one it stands in, or those that use
 * the hook or the helper it stands in. Empty for the app as a whole.
 */
function componentsOf(place: Place, callers: Callers, far = 0): string[] {
  const outermost = place.around.findIndex(isFunction);
  if (outermost < 0 || far > FARTHEST) return [];
  const name = nameOf(place.around, outermost);
  if (/^[A-Z]/.test(name)) return WHOLE.test(name) ? [] : [name];
  return callers.of(place, outermost).flatMap((user) => componentsOf(user, callers, far + 1));
}

/** The names of the screens a place belongs to; none when it is the app as a whole. */
export function screensOf(place: Place, callers: Callers): string[] {
  const { path } = place.module;
  const [, name] = /(?:^|\/)functions\/([^/]+?)(?:\/index)?\.[^/.]+$/.exec(path) ?? [];
  if (name) return [`function ${name}`];
  return [...new Set(componentsOf(place, callers))].map(inWords);
}
