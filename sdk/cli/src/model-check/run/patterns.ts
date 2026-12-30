/** Putting a value where the source says: in a name, a part, or taken apart into several. */

import type { Node, NodeOf } from "../source.js";
import { evaluate, keyOf } from "./evaluate.js";
import { Thrown } from "./machine.js";
import { getMember, setMember } from "./members.js";
import type { Scope } from "./scope.js";
import { isUnknown } from "./unknown.js";

type Put = (name: string, value: unknown) => void;

/** Declares the names in `pattern`, holding `value`. */
export const bind = (pattern: Node, value: unknown, scope: Scope): void =>
  place(pattern, value, scope, (name, part) => scope.declare(name, part));

/** Gives the names and parts in `pattern`, which exist already, `value`. */
export const assign = (pattern: Node, value: unknown, scope: Scope): void =>
  place(pattern, value, scope, (name, part) => scope.assign(name, part));

function place(pattern: Node, value: unknown, scope: Scope, put: Put): void {
  switch (pattern.type) {
    case "Identifier":
      put(pattern.name, value);
      break;
    case "MemberExpression":
      setMember(evaluate(pattern.object, scope), keyOf(pattern, scope), value);
      break;
    case "AssignmentPattern":
      place(pattern.left, value === undefined ? evaluate(pattern.right, scope) : value, scope, put);
      break;
    case "RestElement":
      place(pattern.argument, value, scope, put);
      break;
    case "ArrayPattern":
      placeItems(pattern, value, scope, put);
      break;
    case "ObjectPattern":
      placeFields(pattern, value, scope, put);
      break;
    default:
  }
}

function placeItems(pattern: NodeOf<"ArrayPattern">, value: unknown, scope: Scope, put: Put): void {
  const items = isUnknown(value) ? undefined : itemsOf(value);
  for (const [at, element] of pattern.elements.entries()) {
    if (!element) continue;
    const isRest = element.type === "RestElement";
    const item = items ? items[at] : getMember(value, at, scope.machine);
    place(element, isRest ? (items?.slice(at) ?? value) : item, scope, put);
  }
}

function placeFields(
  { properties }: NodeOf<"ObjectPattern">,
  value: unknown,
  scope: Scope,
  put: Put
): void {
  if (value === null || value === undefined) throw new Thrown("nothing to take apart");
  const taken: unknown[] = [];
  for (const property of properties) {
    if (property.type === "RestElement") {
      const left = isUnknown(value) ? value : { ...value };
      for (const name of taken) if (!isUnknown(left)) Reflect.deleteProperty(left, name as string);
      place(property, left, scope, put);
      continue;
    }
    const key = nameOfKey(property.key, property.computed === true, scope);
    taken.push(key);
    place(property.value, getMember(value, key, scope.machine), scope, put);
  }
}

/** The names a pattern gives a value to. */
export function namesIn(pattern: Node): string[] {
  switch (pattern.type) {
    case "Identifier":
      return [pattern.name];
    case "AssignmentPattern":
      return namesIn(pattern.left);
    case "RestElement":
      return namesIn(pattern.argument);
    case "ArrayPattern":
      return pattern.elements.flatMap((element) => (element ? namesIn(element) : []));
    case "ObjectPattern":
      return pattern.properties.flatMap((each) =>
        namesIn(each.type === "RestElement" ? each : each.value)
      );
    default:
      return [];
  }
}

/** The name a property goes by: written as it is, or worked out in `[ ]`. */
export function nameOfKey(key: Node, computed: boolean, scope: Scope): unknown {
  if (!computed && key.type === "Identifier") return key.name;
  const value = evaluate(key, scope);
  return typeof value === "number" ? String(value) : value;
}

/** Everything in a list, a set, a map or a text. */
export function itemsOf(value: unknown): unknown[] {
  if (Array.isArray(value)) return value;
  if (value instanceof Set || value instanceof Map) return [...value];
  if (typeof value === "string") return Array.from(value);
  throw new Thrown("not a list");
}
