/** Who calls a function: found by the names it goes by, and checked by what is called. */

import { evaluate } from "../run/evaluate.js";
import { originOf } from "../run/functions.js";
import type { Module } from "../run/modules.js";
import { isUnknown } from "../run/unknown.js";
import { type FunctionNode, type Node, ownName, walk } from "../source.js";
import { DEFAULT, type Names, WRAPPERS } from "./names.js";
import { calleeOf, lastName, type Place, placesIn, scopeAt } from "./places.js";

interface Called {
  names: Set<string>;
  /** Reached through an object (`client.load`), where often only the name can be checked. */
  isPart: boolean;
}

const WRAPPER = new RegExp(`^(?:${WRAPPERS})$`);

/** Whether a node is what is in it, as far as calling goes. */
const isTransparent = (node: Node): boolean =>
  /^(?:Logical|Conditional|Await)Expression$/.test(node.type) ||
  (node.type === "CallExpression" && WRAPPER.test(lastName(node.callee) ?? ""));

export class Callers {
  /** The files whose calls are looked at. */
  readonly paths: readonly string[];
  /** What functions are called in this app. */
  private readonly names: Names;
  private readonly read: (path: string) => string;
  private readonly load: (path: string) => Module | undefined;
  private readonly found = new Map<Node, Place[]>();

  constructor(
    paths: readonly string[],
    names: Names,
    read: (path: string) => string,
    load: (path: string) => Module | undefined
  ) {
    this.paths = paths;
    this.names = names;
    this.read = read;
    this.load = load;
  }

  /** The calls of the function that stands at `around[at]` in the file of `place`. */
  of(place: Place, at: number): Place[] {
    const node = place.around[at] as FunctionNode;
    const known = this.found.get(node);
    if (known) return known;
    // Before looking: a function that calls itself is not its own way in.
    this.found.set(node, []);
    const called = this.called(place, at);
    const names = this.names.with(called.names);
    const calls = this.modulesWith(names)
      .flatMap((module) => [...names].flatMap((name) => placesIn(module).get(name) ?? []))
      .filter((call) => isCallOf(call, node, called));
    this.found.set(node, calls);
    return calls;
  }

  /** Whether nothing in the app names the function that stands at `around[at]`. */
  isUnused(place: Place, at: number): boolean {
    const node = place.around[at] as FunctionNode;
    const { names, isPart } = this.called(place, at);
    if (names.size === 0 || names.has(DEFAULT) || isPart) return false;
    let uses = 0;
    for (const module of this.modulesWith(names)) {
      walk(module.program, (each, around) => {
        if (each.type !== "Identifier" || !names.has(each.name)) return;
        const parent = around.at(-1);
        const isItself =
          parent === node || (parent?.type === "VariableDeclarator" && parent.id === each);
        if (!isItself) uses += 1;
      });
    }
    return uses === 0;
  }

  /** The files that have one of the names in them. */
  private modulesWith(names: ReadonlySet<string>): Module[] {
    return this.paths.flatMap((path) => {
      const text = this.read(path);
      return ([...names].some((name) => text.includes(name)) && this.load(path)) || [];
    });
  }

  /** What the function at `around[at]` goes by. */
  private called(place: Place, at: number): Called {
    const { around } = place;
    const node = around[at] as FunctionNode;
    const own = ownName(node);
    let index = at - 1;
    while (index > 0 && isTransparent(around[index] as Node)) index -= 1;
    const holder = around[index] as Node;
    const names = namesFrom(holder);
    return {
      names: new Set([...(own === undefined ? [] : [own]), ...names]),
      isPart:
        "key" in node ||
        /^(?:ObjectProperty|ClassProperty|JSXAttribute)$/.test(holder.type) ||
        (holder.type === "AssignmentExpression" && holder.left.type === "MemberExpression")
    };
  }
}

/** The name that `holder` gives to the value in it. */
function namesFrom(holder: Node): string[] {
  const nameIn = (node: Node): string[] => [lastName(node) ?? []].flat();
  if (holder.type === "ExportDefaultDeclaration") return [DEFAULT];
  if (holder.type === "VariableDeclarator") return nameIn(holder.id);
  if (holder.type === "AssignmentExpression") return nameIn(holder.left);
  if (holder.type === "ObjectProperty" || holder.type === "ClassProperty") {
    return holder.computed ? [] : nameIn(holder.key);
  }
  return holder.type === "JSXAttribute" ? nameIn(holder.name) : [];
}

/** `rows.get(id)` of something unknown is a map's `get`, not that of the app's own client. */
const isOfLanguage = (name = ""): boolean =>
  [Map, Set, Array, String].some(({ prototype }) => name in prototype);

/** Whether the call at `place` calls the function `node`. */
function isCallOf(place: Place, node: FunctionNode, { isPart }: Called): boolean {
  const { machine } = place.module.scope;
  const callee = calleeOf(place.node);
  const mayBe = isPart && !isOfLanguage(lastName(callee));
  const { found } = machine.everyWay(() => evaluate(callee, scopeAt(place)));
  return found.some((called) => {
    const origin = originOf(called);
    return origin ? origin.node === node : mayBe && isUnknown(called);
  });
}
