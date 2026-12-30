/**
 * The source files of an app as trees.
 *
 * Babel's parser reads them. What a type leaves in the tree is taken out here,
 * and the few things Babel says in two ways are said in one, so that whoever
 * reads a tree meets only what runs.
 */

import { parse as parseAll } from "@babel/parser";
import type * as t from "@babel/types";

export type Node = t.Node;
export type Expression = t.Expression;
export type Statement = t.Statement;
export type FunctionNode = t.Function;
export type NodeOf<T extends Node["type"]> = Extract<Node, { type: T }>;

const isNode = (value: unknown): value is Node =>
  typeof value === "object" && value !== null && "type" in value;

/** `x as T`, `x satisfies T`, `x!`, `<T>x`, and `{x}` in a tag: the value is what is in them. */
const AROUND_A_VALUE =
  /^TS(?:As|Satisfies|NonNull|Instantiation)Expression$|^TSTypeAssertion$|^JSXExpressionContainer$/;

/** Babel's own names for what is the same thing here: a step after `?.` is a step, a tag is a name. */
const SAME_AS: Record<string, string | undefined> = {
  OptionalMemberExpression: "MemberExpression",
  OptionalCallExpression: "CallExpression",
  JSXMemberExpression: "MemberExpression",
  JSXIdentifier: "Identifier"
};

/** `node` without its types, or nothing when it is only a type. */
function withoutTypes(node: Node): Node[] {
  if (AROUND_A_VALUE.test(node.type)) {
    return withoutTypes((node as t.TSAsExpression).expression);
  }
  // `constructor(private readonly a)`
  if (node.type === "TSParameterProperty") return withoutTypes(node.parameter);
  if (node.type.startsWith("TS") || ("declare" in node && node.declare)) return [];
  const parts = node as unknown as Record<string, unknown>;
  for (const [name, value] of Object.entries(node)) {
    if (isNode(value)) parts[name] = withoutTypes(value)[0];
    else if (Array.isArray(value)) {
      parts[name] = value.flatMap((item: unknown) => (isNode(item) ? withoutTypes(item) : [item]));
    }
  }
  parts.type = SAME_AS[node.type] ?? node.type;
  return [node];
}

/** The tree of the file at `path`; throws when its text is no program. */
export function parse(path: string, text: string): t.Program {
  const { program } = parseAll(text, {
    sourceType: "module",
    // In a plain `.ts` file `<T>x` is a type, and in all others it is a tag.
    plugins: /\.[mc]?ts$/.test(path) ? ["typescript"] : ["typescript", "jsx"],
    attachComment: false,
    createImportExpressions: true
  });
  withoutTypes(program);
  return program;
}

/** The nodes directly inside `node`, in the order they are written. */
export const childrenOf = (node: Node): Node[] => Object.values(node).flat().filter(isNode);

/** Every node of the tree with the nodes around it, the closest last. */
export function walk(root: Node, visit: (node: Node, around: readonly Node[]) => void): void {
  const around: Node[] = [];
  const enter = (node: Node): void => {
    visit(node, around);
    around.push(node);
    for (const child of childrenOf(node)) enter(child);
    around.pop();
  };
  enter(root);
}

export const isFunction = (node: Node): node is FunctionNode =>
  /^(?:Function|ArrowFunction|(?:Object|Class|ClassPrivate)Method)/.test(node.type);

/** The name that a function was given itself, or as a method. */
export function ownName(node: FunctionNode): string | undefined {
  if ("id" in node && node.id) return node.id.name;
  return "key" in node && !node.computed && node.key.type === "Identifier"
    ? node.key.name
    : undefined;
}

export const lineOf = (node: Node): number => node.loc?.start.line ?? 1;
