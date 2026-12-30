/**
 * What a column must hold, told from how SQL uses it: what is summed is a
 * number, what is compared with a word holds that word.
 *
 * Tables are not described anywhere a command could read, only used. Each use
 * is a vote, and the kind with the most votes wins.
 */

import { measures } from "./measures.js";
import {
  type Constant,
  childrenOf,
  columnOf,
  constantOf,
  functionOf,
  namesOf,
  type SqlNode,
  walk
} from "./sql-tree.js";

/**
 * A month is a text such as `2026-12`, a day number a whole number such as
 * `20261225`, and a day text the same number written as a text.
 */
export type ColumnKind =
  "text" | "number" | "boolean" | "date" | "datetime" | "month" | "dayNumber" | "dayText" | "list";

export interface Uses {
  votes: Map<ColumnKind, number>;
  /** The words it is compared with. */
  words: Set<string>;
  /** The keys read out of it, when it holds JSON. */
  jsonKeys: Set<string>;
}

/** Nothing known yet. */
export const newUses = (): Uses => ({ votes: new Map(), words: new Set(), jsonKeys: new Set() });

export type UsesByColumn = Map<string, Uses>;

export function usesAt(all: UsesByColumn, column: string): Uses {
  const known = all.get(column);
  if (known) return known;
  const made = newUses();
  all.set(column, made);
  return made;
}

export function vote(uses: Uses, kind: ColumnKind, weight = 1): void {
  uses.votes.set(kind, (uses.votes.get(kind) ?? 0) + weight);
}

/** Adds what is said in one place to what others said. */
export function addUses(into: Uses, { votes, words, jsonKeys }: Uses): void {
  for (const [kind, count] of votes) vote(into, kind, count);
  for (const word of words) into.words.add(word);
  for (const key of jsonKeys) into.jsonKeys.add(key);
}

/** What a function takes, and how surely. The first that fits counts. */
const TAKES: Array<[functions: RegExp, kind: ColumnKind, weight: number]> = [
  [
    /^(sum|avg|round|abs|floor|ceil|median|stddev|stddev_samp|quantile_cont|percentile_cont|ln|exp|sqrt|\+|\/|\*|%)$/,
    "number",
    1
  ],
  [
    /^(date_trunc|strftime|year|month|day|dayofweek|week|quarter|last_day|date_part|epoch|time_bucket|age|date_diff|datediff|to_char|isodow|weekday)$/,
    "date",
    2
  ],
  [/^(len|array_length|unnest|list_\w+|array_\w+|cardinality)$/, "list", 4],
  [
    /^(lower|upper|l?r?trim|concat|concat_ws|\|\||substr|substring|left|right|regexp_\w+|replace|split_part|length|strlen|like|!?~~\*?|i?like_escape|starts_with|contains|string_agg)$/,
    "text",
    1
  ],
  [/^-$/, "number", 0.5]
];

const CASTS: Array<[to: RegExp, kind: ColumnKind, weight: number]> = [
  [/DATE|TIMESTAMP/, "date", 2],
  [/INT|DOUBLE|DECIMAL|FLOAT/, "number", 1],
  [/BOOL/, "boolean", 2]
];

/** What a cast makes of something. */
function castTo(node: SqlNode): (typeof CASTS)[0] | undefined {
  const { id = "" } = (node.class === "CAST" ? node.cast_type : {}) as { id?: string };
  return CASTS.find(([type]) => type.test(id));
}

function voteByPlace(node: SqlNode, around: SqlNode, uses: Uses): void {
  const name = functionOf(around);
  const taken = TAKES.find(([functions]) => functions.test(name));
  if (name && taken && around.filter !== node) vote(uses, taken[1], taken[2]);
  const cast = castTo(around);
  if (cast) vote(uses, cast[1], cast[2]);
}

/** Where the uses of the column with these names are counted. */
type UsesOf = (names: string[]) => Uses;

/** Where the uses of the column that `node` is are counted, if it is one. */
function usesFor(node: SqlNode | undefined, usesOf: UsesOf): Uses | undefined {
  const names = columnOf(node);
  return names && usesOf(names);
}

/** A whole number that reads as a day, such as 20261225. */
const isDayNumber = (value: number): boolean =>
  Number.isInteger(value) && value > 19_000_100 && value < 21_001_232;

function voteByText(uses: Uses, value: string, wanted: boolean): void {
  if (/^\d{4}-\d{2}-\d{2}/.test(value)) vote(uses, "date");
  else if (/^\d{4}-\d{2}$/.test(value)) vote(uses, "month", 6);
  else if (/^\d{8}$/.test(value) && isDayNumber(Number(value))) vote(uses, "dayText", 6);
  else {
    if (wanted) uses.words.add(value);
    vote(uses, "text");
  }
}

/** The column is compared with `value`; `wanted` when rows that hold it are kept. */
function voteByValue(uses: Uses, value: Constant | undefined, wanted: boolean): void {
  if (typeof value === "string") voteByText(uses, value, wanted);
  else if (typeof value === "boolean") vote(uses, "boolean", 3);
  else if (typeof value === "number") {
    vote(uses, isDayNumber(value) ? "dayNumber" : "number", isDayNumber(value) ? 6 : 1);
  }
}

/** What an expression holds against what: both sides of `a = b`, `a` of `a IN (b, c)` and `COALESCE(a, 0)`. */
function heldIn(node: SqlNode): Array<[one: SqlNode | undefined, others: SqlNode[]]> {
  const { left, right, input, lower, upper } = node as Record<string, SqlNode>;
  if (node.class === "BETWEEN") return [[input, [lower, upper] as SqlNode[]]];
  if (node.class === "COMPARISON") {
    return [
      [left, [right as SqlNode]],
      [right, [left as SqlNode]]
    ];
  }
  const isOfMany = /^(COMPARE_(NOT_)?IN|OPERATOR_COALESCE)$/.test(node.type ?? "");
  const [first, ...values] = isOfMany ? childrenOf(node) : [];
  return [[first, values]];
}

/** `strftime(day, '%Y-%m')` writes a month: what it is held against is kept that way. */
const isMonth = (node: SqlNode): boolean =>
  functionOf(node) === "strftime" && constantOf(childrenOf(node)[1]) === "%Y-%m";

function fromComparison(node: SqlNode, usesOf: UsesOf): void {
  const wanted = !/NOT|BETWEEN|COALESCE/.test(node.type ?? "");
  for (const [one, others] of heldIn(node)) {
    const uses = others.length ? usesFor(one, usesOf) : undefined;
    for (const other of uses ? others : []) {
      // `day >= DATE '…'`, whatever the text in it is.
      const cast = castTo(other);
      if (cast) vote(uses as Uses, cast[1], cast[2]);
      else voteByValue(uses as Uses, constantOf(other), wanted);
      if (isMonth(other)) vote(uses as Uses, "month", 6);
    }
  }
}

/** `column IN (SELECT other …)`: both hold the same, so the other's name tells of this one. */
function fromSubquery(node: SqlNode, usesOf: UsesOf): void {
  const uses = usesFor(node.child as SqlNode | undefined, usesOf);
  const inside = (node.subquery as { node?: SqlNode } | undefined)?.node;
  const other = columnOf((inside?.select_list as SqlNode[] | undefined)?.[0])?.at(-1);
  if (uses && other) vote(uses, kindByName(other));
}

/** `strptime(CAST(day AS VARCHAR), '%Y%m%d')`: its days are numbers such as 20261225. */
function fromReading(node: SqlNode, usesOf: UsesOf): void {
  const [first, format] = childrenOf(node);
  const uses = constantOf(format) === "%Y%m%d" ? usesFor(first, usesOf) : undefined;
  if (uses) vote(uses, first?.class === "CAST" ? "dayNumber" : "dayText", 6);
}

function fromJson(node: SqlNode, usesOf: UsesOf): void {
  const [holder, key] = childrenOf(node);
  const path = constantOf(key);
  if (typeof path !== "string") return;
  usesFor(holder, usesOf)?.jsonKeys.add(path.replace(/^\$\.?/, ""));
}

/** `column LIKE 'Rent%'`: a row that holds `Rent` is one that is looked for. */
function fromPattern(node: SqlNode, usesOf: UsesOf): void {
  const [first, pattern] = childrenOf(node);
  const text = constantOf(pattern);
  if (typeof text === "string") usesFor(first, usesOf)?.words.add(text.replace(/^%|%$/g, ""));
}

/** Counts each use of a column that `through` comes by in `tree`. */
export function countUses(tree: unknown, usesOf: UsesOf, through = walk): void {
  through(tree, (node, parents) => {
    const names = namesOf(node);
    // A column that stands alone is one, too, though nothing is said of it.
    const uses = names.length ? usesOf(names) : undefined;
    const around = parents.at(-1);
    if (uses && around) voteByPlace(node, around, uses);
    fromComparison(node, usesOf);
    if (node.class === "SUBQUERY") fromSubquery(node, usesOf);
    if (/^(json_extract(_string|_path)?|->>?)$/.test(functionOf(node))) fromJson(node, usesOf);
    if (/^~~\*?$/.test(functionOf(node))) fromPattern(node, usesOf);
    if (/^(try_)?strptime$/.test(functionOf(node))) fromReading(node, usesOf);
  });
}

/** What `tree` says about each column it names, by the column's last name. */
export function readUses(tree: unknown): UsesByColumn {
  const all: UsesByColumn = new Map();
  countUses(tree, (names) => usesAt(all, names.at(-1) as string));
  return all;
}

/** SQL that compares a column with `2026-12` or 20261225 says outright how it is kept. */
export const isWritten = (kind: ColumnKind | undefined): kind is ColumnKind =>
  kind === "dayNumber" || kind === "dayText" || kind === "month";

/** The kind with the most votes; the first one voted for when two have the same. */
export function mostVoted({ votes }: Uses): ColumnKind | undefined {
  let best: ColumnKind | undefined;
  for (const [kind, count] of votes) if (count > (votes.get(best as ColumnKind) ?? 0)) best = kind;
  return best;
}

const NAMED: Array<[name: RegExp, kind: ColumnKind]> = [
  [
    /_(count|days|qty)$|(^|_)(n|num|no|idx|index|seq|level|size|length|width|height|delta|diff|limit|min|max|avg|sum|cnt)$/i,
    "number"
  ],
  [/(^|_)(date|day|month|week|at|on|time|since|until|start|end|from|to)$/i, "date"],
  [
    /^(is|has|was|can|should|requires|needs|allows)_|_flag$|^(active|deleted|voided|listed|enabled|archived)$/i,
    "boolean"
  ],
  [
    /(id|guid|name|code|sku|status|type|kind|city|state|region|market|email|phone|label|title|description|category|currency|number|url|address|key|note|memo|text|account|company|platform|source|side|bucket|medium|campaign|channel|method|reason|class|group|stage|tier|severity|priority|basis|action|scope|mode|color|uom|timezone|path|file|payee|vendor|supplier|customer|person|centre|center|_by)$/i,
    "text"
  ]
];

/** What a column of this name most likely holds, when nothing uses it in a telling way. */
export const kindByName = (name: string): ColumnKind =>
  NAMED.find(([says]) => says.test(name))?.[1] ?? (measures(name) ? "number" : "text");
