/**
 * The names of a block whose statements were not run.
 *
 * To know what a call in the middle of a screen is handed, only the few names
 * it uses matter, not the hundred lines above it. So a name is worked out when
 * it is asked for: first what it was declared as, then every later statement
 * that changes it.
 */

import { childrenOf, isFunction, type Node, type Statement } from "../source.js";
import { evaluate } from "./evaluate.js";
import { makeFunction } from "./functions.js";
import { bind, namesIn } from "./patterns.js";
import { type Importer, Scope } from "./scope.js";
import { runStatement } from "./statements.js";
import { Unknown } from "./unknown.js";

/** The name that a file's default export goes by when it has none. */
export const DEFAULT = "default export";

type Maker = (scope: Scope) => void;

interface BlockNames {
  makers: Map<string, Maker>;
  /** The statements that change a name after it was declared, in their order. */
  changes: Map<string, Statement[]>;
}

const KNOWN = new WeakMap<readonly Statement[], BlockNames>();

/** What a block declares and what it changes, worked out once per block. */
function namesOf(statements: readonly Statement[]): BlockNames {
  const known = KNOWN.get(statements);
  if (known) return known;
  const names: BlockNames = { makers: new Map(), changes: new Map() };
  for (const statement of statements) {
    for (const [name, make] of declaredBy(statement)) names.makers.set(name, make);
    for (const name of new Set(changedBy(statement))) {
      names.changes.set(name, [...(names.changes.get(name) ?? []), statement]);
    }
  }
  KNOWN.set(statements, names);
  return names;
}

const valued = (name: string, value: (scope: Scope) => unknown): [string, Maker] => [
  name,
  (scope) => scope.declare(name, value(scope))
];

/** The names that a statement declares, with how each is made. */
export function declaredBy(statement: Node | null | undefined): [name: string, make: Maker][] {
  switch (statement?.type) {
    case "VariableDeclaration":
      return statement.declarations.flatMap(({ id, init }) => {
        const make: Maker = (scope) => bind(id, init ? evaluate(init, scope) : undefined, scope);
        return namesIn(id).map((name): [string, Maker] => [name, make]);
      });
    case "FunctionDeclaration":
      return [valued(statement.id?.name ?? DEFAULT, (scope) => makeFunction(statement, scope))];
    case "ExportNamedDeclaration":
      return declaredBy(statement.declaration);
    case "ExportDefaultDeclaration": {
      const { declaration } = statement;
      if (declaration.type === "FunctionDeclaration") return declaredBy(declaration);
      return [valued(DEFAULT, (scope) => evaluate(declaration, scope))];
    }
    case "ImportDeclaration":
      return statement.specifiers.map((each) => {
        const source = statement.source.value;
        return valued(each.local.name, (scope) => scope.imported(source, importedName(each)));
      });
    default:
      return [];
  }
}

type Specifier = Extract<Node, { type: `Import${"" | "Default" | "Namespace"}Specifier` }>;

/** The name in the other file; `*` is all of it. */
function importedName(specifier: Specifier): string {
  if (specifier.type === "ImportDefaultSpecifier") return "default";
  if (specifier.type === "ImportNamespaceSpecifier") return "*";
  const { imported } = specifier;
  return imported.type === "Identifier" ? imported.name : imported.value;
}

const CHANGING_CALLS = /^(?:push|pop|shift|unshift|splice|sort|reverse|fill|set|add|delete|clear)$/;

/** The name at the start of `name.part[0].other`. */
function rootOf(node: Node | undefined): string[] {
  if (node?.type === "Identifier") return [node.name];
  return node?.type === "MemberExpression" ? rootOf(node.object) : [];
}

function changedHere(node: Node): string[] {
  if (node.type === "AssignmentExpression") return [...namesIn(node.left), ...rootOf(node.left)];
  if (node.type === "UpdateExpression") return rootOf(node.argument);
  if (node.type === "UnaryExpression")
    return node.operator === "delete" ? rootOf(node.argument) : [];
  if (node.type !== "CallExpression" || node.callee.type !== "MemberExpression") return [];
  const { object, property } = node.callee;
  const name = property.type === "Identifier" ? property.name : "";
  if (name === "assign") return rootOf(node.arguments[0]);
  return CHANGING_CALLS.test(name) ? rootOf(object) : [];
}

const DECLARES = /Declaration$/;

/** The names a statement may change when it runs, functions it only defines left out. */
function changedBy(statement: Statement): string[] {
  const look = (node: Node): string[] => [
    ...changedHere(node),
    ...childrenOf(node).flatMap((child) => (isFunction(child) ? [] : look(child)))
  ];
  return DECLARES.test(statement.type) ? [] : look(statement);
}

export class LazyScope extends Scope {
  private readonly names: BlockNames;
  /** Statements from here on have not happened yet for the place that is read. */
  private readonly until: number;
  /** Of a file: what it gets from others. */
  private readonly importer?: Importer;
  private readonly run = new Set<Statement>();

  constructor(
    statements: readonly Statement[],
    around: Pick<Scope, "machine" | "parent">,
    { until = Number.POSITIVE_INFINITY, importer }: { until?: number; importer?: Importer } = {}
  ) {
    super(around.machine, around.parent);
    this.names = namesOf(statements);
    this.until = until;
    this.importer = importer;
  }

  override own(name: string): { value: unknown } | undefined {
    if (!this.bindings.has(name)) this.make(name);
    return this.bindings.get(name);
  }

  private make(name: string): void {
    const make = this.names.makers.get(name);
    if (!make) return;
    // Whoever asks while it is being made, asks for something that is not there yet.
    this.declare(name, new Unknown());
    make(this);
    for (const statement of this.names.changes.get(name) ?? []) {
      if ((statement.start ?? 0) >= this.until || this.run.has(statement)) continue;
      this.run.add(statement);
      runStatement(statement, this);
    }
  }

  override imported(source: unknown, name: string): unknown {
    return this.importer ? this.importer(source, name) : super.imported(source, name);
  }
}
