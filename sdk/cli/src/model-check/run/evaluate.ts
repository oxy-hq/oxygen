/** What an expression of the source comes to, as far as the source tells. */

import type { Node, NodeOf } from "../source.js";
import { globalValue, isMadeByNew, spreadInto } from "./built-ins.js";
import { makeFunction } from "./functions.js";
import {
  ANY,
  callMember,
  callValue,
  getMember,
  guarded,
  removeMember,
  setMember
} from "./members.js";
import { assign, itemsOf, nameOfKey } from "./patterns.js";
import type { Scope } from "./scope.js";
import { HOLE, isUnknown, open, Unknown, Unreadable, unknownOf } from "./unknown.js";

type Evaluators = { [T in Node["type"]]?: (node: NodeOf<T>, scope: Scope) => unknown };

/** What is in no line here (a class, a tag, `yield`) is unknown. */
const EVALUATORS: Evaluators = {
  Identifier: ({ name }, scope) => {
    const binding = scope.find(name);
    return binding ? binding.value : globalValue(name, scope.machine);
  },
  StringLiteral: ({ value }) => value,
  NumericLiteral: ({ value }) => value,
  BooleanLiteral: ({ value }) => value,
  NullLiteral: () => null,
  RegExpLiteral: ({ pattern, flags }) => guarded(() => new RegExp(pattern, flags), undefined, []),
  TemplateLiteral: evaluateTemplate,
  ArrayExpression: ({ elements }, scope) => evaluateItems(elements, scope),
  ObjectExpression: evaluateObject,
  FunctionExpression: makeFunction,
  ArrowFunctionExpression: makeFunction,
  UnaryExpression: evaluateUnary,
  UpdateExpression: ({ operator, prefix, argument }, scope) => {
    const before = evaluate(argument, scope);
    const after = combine(operator === "++" ? "+" : "-", before, 1);
    assign(argument, after, scope);
    return prefix ? after : before;
  },
  BinaryExpression: ({ operator, left, right }, scope) =>
    combine(operator, evaluate(left, scope), evaluate(right, scope)),
  LogicalExpression: ({ operator, left, right }, scope) => choose(operator, left, right, scope),
  AssignmentExpression: evaluateAssignment,
  ConditionalExpression: ({ test, consequent, alternate }, scope) => {
    const truth = evaluate(test, scope);
    if (isUnknown(truth) && isPlain(consequent) && isPlain(alternate)) return unknownOf([truth]);
    return evaluate(scope.machine.isTrue(truth) ? consequent : alternate, scope);
  },
  SequenceExpression: ({ expressions }, scope) =>
    expressions.map((each) => evaluate(each, scope)).at(-1),
  CallExpression: evaluateCall,
  NewExpression: ({ callee, arguments: args }, scope) => {
    const made = evaluate(callee, scope);
    const given = evaluateItems(args, scope);
    return isMadeByNew(made) ? callValue(made, given, scope.machine) : unknownOf([made, ...given]);
  },
  MemberExpression: (node, scope) => {
    const object = evaluate(node.object, scope);
    if (isMissing(object) && mayEnd(node)) return undefined;
    return getMember(object, keyOf(node, scope), scope.machine);
  },
  // Nothing here ever waits: a promise is its answer.
  AwaitExpression: ({ argument }, scope) => evaluate(argument, scope),
  ThisExpression: (_, scope) => scope.whatThisIs() ?? new Unknown(),
  ImportExpression: ({ source }, scope) => scope.imported(evaluate(source, scope), "*")
};

export function evaluate(node: Node, scope: Scope): unknown {
  scope.machine.step();
  const evaluator = EVALUATORS[node.type];
  try {
    return evaluator ? evaluator(node as never, scope) : new Unknown();
  } catch (error) {
    // JavaScript itself had to look inside a value, to make a text of it for example.
    if (error instanceof Unreadable) return unknownOf([error.value]);
    throw error;
  }
}

const isMissing = (value: unknown): boolean => value === null || value === undefined;

/** A number, or yes or no: which of two it is says nothing about what a question names. */
const isPlain = ({ type }: Node): boolean => /^(?:Numeric|Boolean|Null)Literal$/.test(type);

const textOf = (value: unknown): string =>
  isUnknown(value) ? (value.hints.text ?? HOLE) : String(guarded(() => String(value), null, []));

function evaluateTemplate({ quasis, expressions }: NodeOf<"TemplateLiteral">, scope: Scope) {
  const values = expressions.map((part) => evaluate(part, scope));
  const text = quasis
    .map(({ value }, at) => (value.cooked ?? "") + (at < values.length ? textOf(values[at]) : ""))
    .join("");
  return values.some(isUnknown) ? unknownOf(values, { text }) : text;
}

function evaluateItems(nodes: readonly (Node | null)[], scope: Scope): unknown[] {
  return nodes.flatMap((node) => {
    if (!node) return [undefined];
    if (node.type !== "SpreadElement") return [evaluate(node, scope)];
    const value = evaluate(node.argument, scope);
    return isUnknown(value) ? [value.part(ANY)] : itemsOf(value);
  });
}

function evaluateObject({ properties }: NodeOf<"ObjectExpression">, scope: Scope): unknown {
  const made = {};
  for (const property of properties) {
    if (property.type === "SpreadElement") {
      spreadInto(made, evaluate(property.argument, scope));
      continue;
    }
    const key = nameOfKey(property.key, property.computed === true, scope);
    const isMethod = property.type === "ObjectMethod";
    const value = isMethod ? makeFunction(property, scope) : evaluate(property.value, scope);
    if (isMethod && property.kind !== "method") open(made, new Unknown());
    else setMember(made, key, value);
  }
  return made;
}

function evaluateUnary({ operator, argument }: NodeOf<"UnaryExpression">, scope: Scope): unknown {
  if (operator === "delete") {
    if (argument.type === "MemberExpression") {
      removeMember(evaluate(argument.object, scope), keyOf(argument, scope));
    }
    return true;
  }
  const value = evaluate(argument, scope);
  if (operator === "void") return undefined;
  if (isUnknown(value)) return operator === "!" ? value.not() : unknownOf([value]);
  if (operator === "!") return !value;
  if (operator === "typeof") return typeof value;
  if (operator === "~") return new Unknown();
  return guarded(() => (operator === "-" ? -(value as number) : Number(value)), undefined, []);
}

/* biome-ignore-start lint/suspicious/noDoubleEquals: these ARE the operators. */
const OPERATORS: Record<string, ((left: never, right: never) => unknown) | undefined> = {
  "===": (left, right) => left === right,
  "!==": (left, right) => left !== right,
  "==": (left, right) => left == right,
  "!=": (left, right) => left != right,
  "<": (left, right) => left < right,
  ">": (left, right) => left > right,
  "<=": (left, right) => left <= right,
  ">=": (left, right) => left >= right,
  "+": (left, right) => (left as number) + (right as number),
  "-": (left, right) => left - right,
  "*": (left, right) => left * right,
  "/": (left, right) => left / right,
  "%": (left, right) => left % right,
  in: (left, right) => Object.hasOwn(right, left)
};
/* biome-ignore-end lint/suspicious/noDoubleEquals: these ARE the operators. */

/** What `left operator right` gives. */
export function combine(operator: string, left: unknown, right: unknown): unknown {
  if (!isUnknown(left) && !isUnknown(right)) {
    const work = OPERATORS[operator];
    return work ? guarded(work as () => unknown, undefined, [left, right]) : new Unknown();
  }
  const [whole, value] = isUnknown(left) ? [left, right] : [right as Unknown, left];
  if (/^[!=]==?$/.test(operator) && typeof value !== "object") {
    // `view === "day"`, where nobody knows the view: the same answer wherever it is asked.
    return operator.startsWith("!") ? whole.is(value).not() : whole.is(value);
  }
  const isText = (side: unknown): boolean =>
    typeof side === "string" || (isUnknown(side) && side.hints.text !== undefined);
  const text = operator === "+" && (isText(left) || isText(right));
  return unknownOf([left, right], text ? { text: textOf(left) + textOf(right) } : {});
}

/** `left && right`, `left || right` and `left ?? right`. */
function choose(operator: string, left: Node, right: Node, scope: Scope): unknown {
  const { machine } = scope;
  const first = evaluate(left, scope);
  if (isUnknown(first) && operator !== "&&" && isPlain(right)) return first;
  const goesOn =
    operator === "??" ? machine.isMissing(first) : machine.isTrue(first) === (operator === "&&");
  if (goesOn) return evaluate(right, scope);
  return operator === "&&" && isUnknown(first) ? undefined : first;
}

function evaluateAssignment(node: NodeOf<"AssignmentExpression">, scope: Scope): unknown {
  const { left, right } = node;
  const operator = node.operator.slice(0, -1);
  let value: unknown;
  if (operator === "") value = evaluate(right, scope);
  else if (/[&|?]{2}/.test(operator)) value = choose(operator, left, right, scope);
  else value = combine(operator, evaluate(left, scope), evaluate(right, scope));
  assign(left, value, scope);
  return value;
}

/** The name of the part a step reads. */
export function keyOf({ computed, property }: NodeOf<"MemberExpression">, scope: Scope): unknown {
  if (computed) return evaluate(property, scope);
  return property.type === "Identifier" ? property.name : new Unknown();
}

/** Whether a `?.` stands on the way to `node`, so that there may be nothing to read. */
function mayEnd(node: Node): boolean {
  if (node.type !== "MemberExpression" && node.type !== "CallExpression") return false;
  return Boolean(node.optional) || mayEnd("object" in node ? node.object : node.callee);
}

function evaluateCall(node: NodeOf<"CallExpression">, scope: Scope): unknown {
  const { callee } = node;
  const { machine } = scope;
  if (callee.type !== "MemberExpression") {
    const fn = evaluate(callee, scope);
    if (isMissing(fn) && mayEnd(node)) return undefined;
    return callValue(fn, evaluateItems(node.arguments, scope), machine);
  }
  const object = evaluate(callee.object, scope);
  if (isMissing(object) && mayEnd(callee)) return undefined;
  const key = keyOf(callee, scope);
  if (node.optional && isMissing(getMember(object, key, machine))) return undefined;
  return callMember(object, key, evaluateItems(node.arguments, scope), machine);
}
