/** The calls in a file, and what the names around each of them stand for. */

import { spreadInto } from "../run/built-ins.js";
import { evaluate } from "../run/evaluate.js";
import { scopeOfCall } from "../run/functions.js";
import { ANY, oneOf } from "../run/members.js";
import type { Module } from "../run/modules.js";
import { LazyScope } from "../run/names.js";
import { namesIn } from "../run/patterns.js";
import { Later, type Scope } from "../run/scope.js";
import { bindItem, itemsOfLoop } from "../run/statements.js";
import { isUnknown, Unknown } from "../run/unknown.js";
import { type FunctionNode, isFunction, type Node, type NodeOf, walk } from "../source.js";

/** A call, or a component put on the screen, and everything it stands in, outermost first. */
export interface Place {
  module: Module;
  node: NodeOf<"CallExpression" | "JSXElement">;
  around: readonly Node[];
}

/** What is called at a place. */
export const calleeOf = (node: Place["node"]): Node =>
  node.type === "CallExpression" ? node.callee : node.openingElement.name;

/** The last name of what is called: `load` for `load(…)` and for `client.load(…)`. */
export function lastName(callee: Node): string | undefined {
  if (callee.type === "Identifier") return callee.name;
  return callee.type === "MemberExpression" && !callee.computed
    ? lastName(callee.property)
    : undefined;
}

const INDEX = new WeakMap<Module, Map<string, Place[]>>();

/** The calls in a file by the last name of what they call. */
export function placesIn(module: Module): Map<string, Place[]> {
  const known = INDEX.get(module);
  if (known) return known;
  const index = new Map<string, Place[]>();
  walk(module.program, (node, around) => {
    if (node.type !== "CallExpression" && node.type !== "JSXElement") return;
    const name = lastName(calleeOf(node));
    if (name === undefined) return;
    index.set(name, [...(index.get(name) ?? []), { module, node, around: [...around] }]);
  });
  INDEX.set(module, index);
  return index;
}

/** Calls that hand each item of a list to a function. */
const EACH = /^(?:map|flatMap|forEach|filter|find|some|every)$/;

/** What a function is called with where nobody says: anything, or one of the items it is for. */
function likelyArguments(node: FunctionNode, parent: Node | undefined, scope: Scope): unknown[] {
  const anything = node.params.map(() => new Unknown(new Set([node])));
  if (parent?.type !== "CallExpression" || parent.arguments[0] !== node) return anything;
  const { callee } = parent;
  if (callee.type !== "MemberExpression" || !EACH.test(lastName(callee) ?? "")) return anything;
  const list = once(() => evaluate(callee.object, scope));
  const at = once(() => {
    const items = list();
    const isKnown = Array.isArray(items) && items.length > 0;
    return isKnown ? oneOf([...items.keys()], scope.machine) : new Unknown();
  });
  const item = (): unknown => {
    const items = list();
    // An item of an unknown list is unknown for the same reason as the list.
    if (isUnknown(items)) return items.part(ANY);
    return typeof at() === "number" ? (items as unknown[])[at() as number] : anything[0];
  };
  return [new Later(item), new Later(at), new Later(list)];
}

/** Hands out what `make` gives, made when it is first asked for. */
function once<T>(make: () => T): () => T {
  let made: { value: T } | undefined;
  return () => {
    made ??= { value: make() };
    return made.value;
  };
}

/** The names that `node` adds for `next`, which stands in it, on the way to `until`. */
function enter(node: Node, next: Node, scope: Scope, until: number): Scope {
  const around = { machine: scope.machine, parent: scope };
  if (node.type === "BlockStatement") return new LazyScope(node.body, around, { until });
  if (node.type === "SwitchCase") return new LazyScope(node.consequent, around, { until });
  const isLoop = node.type === "ForOfStatement" || node.type === "ForInStatement";
  if (!isLoop || next !== node.body) return scope;
  const inside = scope.inside();
  const bindOne = (): void =>
    bindItem(node, oneOf(itemsOfLoop(node, scope), scope.machine), inside);
  if (node.left.type === "VariableDeclaration") {
    inside.declareLater(
      node.left.declarations.flatMap(({ id }) => namesIn(id)),
      bindOne
    );
  }
  return inside;
}

/**
 * What the names at a place stand for, seen from `scope`, which belongs to
 * `around[from - 1]`. Functions on the way are entered as if anybody called
 * them.
 */
export function scopeWithin(
  { around, node }: Pick<Place, "around" | "node">,
  from: number,
  scope: Scope
): Scope {
  let at = scope;
  for (let index = from; index < around.length; index += 1) {
    const each = around[index] as Node;
    const next = around[index + 1] ?? node;
    if (!isFunction(each)) at = enter(each, next, at, node.start ?? 0);
    else if (!each.params.includes(next as never)) {
      const args = likelyArguments(each, around[index - 1], at);
      at = scopeOfCall(each, at, args, at.whatThisIs());
    }
  }
  return at;
}

/** What the names at a place stand for, whoever led there. */
export const scopeAt = (place: Place): Scope => scopeWithin(place, 1, place.module.scope);

/** What it is called with, each part worked out when it is needed. */
export function givenAt({ node }: Place, scope: Scope): unknown[] {
  if (node.type === "JSXElement") return [propsOf(node, scope)];
  return node.arguments.map((argument) =>
    argument.type === "SpreadElement" ? new Unknown() : new Later(() => evaluate(argument, scope))
  );
}

/** What a component is given. Each part is worked out when the component reads it. */
function propsOf({ openingElement }: NodeOf<"JSXElement">, scope: Scope): object {
  const props = {};
  for (const attribute of openingElement.attributes) {
    if (attribute.type === "JSXSpreadAttribute") {
      spreadInto(props, evaluate(attribute.argument, scope));
      continue;
    }
    const { name, value } = attribute;
    const get = (): unknown => (value ? evaluate(value, scope) : true);
    const given = { configurable: true, enumerable: true, get };
    Object.defineProperty(props, lastName(name) ?? "", given);
  }
  return props;
}
