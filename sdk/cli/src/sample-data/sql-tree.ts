/**
 * A parsed SQL text, as DuckDB writes its parse tree out, and the few things
 * the made-up data reads off it.
 */

export interface SqlNode {
  /** What sort of expression it is: COLUMN_REF, FUNCTION, CASE … */
  class?: string;
  type?: string;
  alias?: string;
  [key: string]: unknown;
}

/** Gives `false` to go no deeper. */
type Visit = (node: SqlNode, parents: SqlNode[]) => unknown;

/** Every node of a tree, outermost first, each with the expressions around it. */
export function walk(tree: unknown, visit: Visit, parents: SqlNode[] = []): void {
  if (Array.isArray(tree)) {
    for (const part of tree) walk(part, visit, parents);
    return;
  }
  if (tree === null || typeof tree !== "object") return;
  const node = tree as SqlNode;
  if ((node.class || node.type) && visit(node, parents) === false) return;
  const inside = node.class ? [...parents, node] : parents;
  for (const part of Object.values(node)) walk(part, visit, inside);
}

/** As {@link walk}, without the SELECTs inside. */
export const walkOne = (part: unknown, visit: Visit): void =>
  walk(part, (node, parents) => (node.type === "SELECT_NODE" ? false : visit(node, parents)));

const nodeAt = (node: SqlNode | undefined, key: string): SqlNode | undefined =>
  node?.[key] as SqlNode | undefined;

export const childrenOf = (node: SqlNode): SqlNode[] => (node.children ?? []) as SqlNode[];

/** The function's name in lower case, or an empty text. */
export const functionOf = (node: SqlNode | undefined): string =>
  node?.class === "FUNCTION" ? String(node.function_name).toLowerCase() : "";

/** `x` of `CAST(x AS …)`, however many casts are around it. */
export const uncast = (node: SqlNode | undefined): SqlNode | undefined =>
  node?.class === "CAST" ? uncast(nodeAt(node, "child")) : node;

/** Words for this moment, which the parser takes for columns. */
const CLOCK = /^(current_(date|time|timestamp)|localtime(stamp)?)$/i;

/** The names of a column as it is written: `["orders", "total"]`. */
export function namesOf(node: SqlNode): string[] {
  const names = node.class === "COLUMN_REF" ? (node.column_names as string[]) : [];
  return CLOCK.test(names.join(".")) ? [] : names;
}

/** What gives back the value of a column in another case, or that of one of its rows. */
const SAME_WORD = new Set(["lower", "upper", "trim", "max", "min", "any_value"]);

/** The names of the one column whose values an expression has, also behind a cast. */
export function columnOf(node: SqlNode | undefined): string[] | undefined {
  const bare = uncast(node);
  if (!bare) return undefined;
  const names = namesOf(bare);
  if (names.length) return names;
  return SAME_WORD.has(functionOf(bare)) ? columnOf(childrenOf(bare)[0]) : undefined;
}

export type Constant = string | number | boolean;

/** `t` or `f` as a boolean: how the parser writes `true` and `false`. */
const isTruth = (node: SqlNode | undefined): boolean =>
  node?.class === "CAST" && (node.cast_type as unknown as { id?: string })?.id === "BOOLEAN";

/** The value of a constant, also behind a cast; `undefined` for NULL and for anything else. */
export function constantOf(node: SqlNode | undefined): Constant | undefined {
  const held = nodeAt(uncast(node), "value");
  if (uncast(node)?.class !== "CONSTANT" || !held || held.is_null) return undefined;
  if (isTruth(node)) return held.value === "t";
  const { id, type_info: info } = held.type as unknown as {
    id: string;
    type_info?: { scale?: number };
  };
  if (id === "VARCHAR") return String(held.value);
  // A decimal is its digits here, and its type says how many follow the point.
  const number = Number(held.value) / Number(`1e${info?.scale ?? 0}`);
  return Number.isFinite(number) ? number : undefined;
}
