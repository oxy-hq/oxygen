/** The functions of the source being read, as functions that can be called. */

import type { FunctionNode } from "../source.js";
import { evaluate } from "./evaluate.js";
import { bind, namesIn } from "./patterns.js";
import { Later, now, type Scope } from "./scope.js";
import { runBlock } from "./statements.js";
import { Unknown } from "./unknown.js";

interface Origin {
  node: FunctionNode;
  /** What the function sees around it. */
  scope: Scope;
}

const ORIGINS = new WeakMap<object, Origin>();

/** Where a value was written, when it is a function of the source. */
export const originOf = (value: unknown): Origin | undefined =>
  typeof value === "function" ? ORIGINS.get(value) : undefined;

export function makeFunction(node: FunctionNode, scope: Scope): (...args: unknown[]) => unknown {
  const made = function (this: unknown, ...args: unknown[]): unknown {
    if (node.generator) return new Unknown();
    const names = scopeOfCall(node, scope, args, this);
    if (node.body.type !== "BlockStatement") return evaluate(node.body, names);
    const ending = runBlock(node.body.body, names.inside());
    return ending?.kind === "return" ? ending.value : undefined;
  };
  ORIGINS.set(made, { node, scope });
  return made;
}

/** The names of a function's parameters, holding what it was called with, now or `Later`. */
export function scopeOfCall(
  node: FunctionNode,
  around: Scope,
  args: readonly unknown[],
  self: unknown
): Scope {
  const scope = around.inside();
  if (node.type !== "ArrowFunctionExpression") scope.self = { value: self };
  if (node.type === "FunctionExpression" && node.id) {
    scope.declare(node.id.name, makeFunction(node, around));
  }
  for (const [at, param] of node.params.entries()) {
    const given = args[at];
    if (param.type === "Identifier") scope.declare(param.name, given);
    else if (param.type === "RestElement") bind(param, args.slice(at).map(now), scope);
    else if (!(given instanceof Later)) bind(param, given, scope);
    else scope.declareLater(namesIn(param), () => bind(param, given.make(), scope));
  }
  return scope;
}
