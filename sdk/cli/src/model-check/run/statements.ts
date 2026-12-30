/** Running the statements of a function of the source, one after the other. */

import type { Node, NodeOf, Statement } from "../source.js";
import { combine, evaluate } from "./evaluate.js";
import { makeFunction } from "./functions.js";
import { GivenUp, Thrown } from "./machine.js";
import { ANY } from "./members.js";
import { assign, bind, itemsOf } from "./patterns.js";
import type { Scope } from "./scope.js";
import { isUnknown, Unknown } from "./unknown.js";

/** What ended a piece of the program before its last statement. */
type Ending = { kind: "return"; value: unknown } | { kind: "break" | "continue" } | undefined;

type Runners = { [T in Statement["type"]]?: (node: NodeOf<T>, scope: Scope) => Ending };

const RUNNERS: Runners = {
  VariableDeclaration: (node, scope) => {
    for (const { id, init } of node.declarations) bind(id, init && evaluate(init, scope), scope);
    return undefined;
  },
  BlockStatement: ({ body }, scope) => runBlock(body, scope.inside()),
  ExpressionStatement: ({ expression }, scope) => {
    evaluate(expression, scope);
    return undefined;
  },
  ReturnStatement: ({ argument }, scope) => ({
    kind: "return",
    value: argument ? evaluate(argument, scope) : undefined
  }),
  ThrowStatement: ({ argument }, scope) => {
    throw new Thrown(evaluate(argument, scope));
  },
  BreakStatement: () => ({ kind: "break" }),
  ContinueStatement: () => ({ kind: "continue" }),
  IfStatement: ({ test, consequent, alternate }, scope) => {
    if (scope.machine.isTrue(evaluate(test, scope))) return runStatement(consequent, scope);
    return alternate ? runStatement(alternate, scope) : undefined;
  },
  ForStatement: ({ init, test, update, body }, around) => {
    const scope = around.inside();
    if (init?.type === "VariableDeclaration") runStatement(init, scope);
    else if (init) evaluate(init, scope);
    return repeat(test, body, scope, update);
  },
  WhileStatement: ({ test, body }, scope) => repeat(test, body, scope),
  DoWhileStatement: ({ test, body }, scope) => {
    const ending = runStatement(body, scope.inside());
    return ending && ending.kind !== "continue" ? handedOn(ending) : repeat(test, body, scope);
  },
  ForOfStatement: (node, scope) => forEach(node, scope),
  ForInStatement: (node, scope) => forEach(node, scope),
  SwitchStatement: runSwitch,
  /** A loop with a name can be left from inside of another one, which nobody follows here. */
  LabeledStatement: () => {
    throw new GivenUp();
  },
  TryStatement: ({ block, handler, finalizer }, scope) => {
    let ending: Ending;
    try {
      ending = runStatement(block, scope);
    } catch (error) {
      if (!(error instanceof Thrown) || !handler) throw error;
      const caught = scope.inside();
      if (handler.param) bind(handler.param, error.value ?? new Unknown(), caught);
      ending = runStatement(handler.body, caught);
    }
    return (finalizer ? runStatement(finalizer, scope) : undefined) ?? ending;
  }
};

export function runStatement(node: Statement, scope: Scope): Ending {
  scope.machine.step();
  return RUNNERS[node.type]?.(node as never, scope);
}

/** Runs `statements` in `scope`; their functions are there from the start. */
export function runBlock(statements: readonly Statement[], scope: Scope): Ending {
  for (const statement of statements) {
    if (statement.type === "FunctionDeclaration" && statement.id) {
      scope.declare(statement.id.name, makeFunction(statement, scope));
    }
  }
  for (const statement of statements) {
    const ending = runStatement(statement, scope);
    if (ending) return ending;
  }
  return undefined;
}

/** What a loop that was ended hands on: a `break` of its own ends here. */
const handedOn = (ending: Ending): Ending => (ending?.kind === "return" ? ending : undefined);

/** Goes round while `test` holds. When nobody knows, once: that shows what the body does. */
function repeat(
  test: Node | null | undefined,
  body: Statement,
  scope: Scope,
  update?: Node | null
): Ending {
  for (let unsure = 0; unsure < 2; ) {
    const goesOn = test ? evaluate(test, scope) : true;
    if (isUnknown(goesOn)) unsure += 1;
    if (!goesOn || unsure === 2) return undefined;
    const ending = runStatement(body, scope.inside());
    if (ending && ending.kind !== "continue") return handedOn(ending);
    if (update) evaluate(update, scope);
  }
  return undefined;
}

type ForEach = NodeOf<"ForOfStatement" | "ForInStatement">;

/** What `for … of` or `for … in` goes over. */
export function itemsOfLoop({ type, right }: ForEach, scope: Scope): unknown[] {
  const value = evaluate(right, scope);
  if (isUnknown(value)) return [value.part(ANY)];
  return type === "ForInStatement" ? Object.keys(value as object) : [...itemsOf(value)];
}

/** Puts the item of this round where the head of the loop says. */
export function bindItem({ left }: ForEach, item: unknown, scope: Scope): void {
  if (left.type !== "VariableDeclaration") assign(left, item, scope);
  else if (left.declarations[0]) bind(left.declarations[0].id, item, scope);
}

function forEach(node: ForEach, around: Scope): Ending {
  for (const item of itemsOfLoop(node, around)) {
    const scope = around.inside();
    bindItem(node, item, scope);
    const ending = runStatement(node.body, scope);
    if (ending && ending.kind !== "continue") return handedOn(ending);
  }
  return undefined;
}

function runSwitch({ discriminant, cases }: NodeOf<"SwitchStatement">, around: Scope): Ending {
  const scope = around.inside();
  const value = evaluate(discriminant, scope);
  const fits = ({ test }: NodeOf<"SwitchCase">): boolean =>
    Boolean(test && scope.machine.isTrue(combine("===", value, evaluate(test, scope))));
  const found = cases.findIndex(fits);
  const from = found === -1 ? cases.findIndex(({ test }) => !test) : found;
  if (from === -1) return undefined;
  const ending = runBlock(
    cases.slice(from).flatMap(({ consequent }) => consequent),
    scope
  );
  return ending?.kind === "break" ? undefined : ending;
}
