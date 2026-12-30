/** What the made-up world is asked for one of the app's own tables. */

import type { OwnColumn, OwnRule, OwnTable } from "./own-tables-shape.js";
import type { ColumnType, TableColumn, TableShape } from "./world.js";

const TYPES: Array<[types: RegExp, type: ColumnType]> = [
  [/^int[248]$/, "integer"],
  [/^(numeric|float4|float8)$/, "number"],
  [/^bool$/, "boolean"],
  [/^date$/, "date"],
  [/^timestamp(tz)?$/, "datetime"],
  [/^(text|varchar|bpchar|uuid|enum|citext)$/, "string"]
];

/**
 * What a column of this type holds, in the words of the made-up world; `undefined`
 * for JSON, but for a list such as `item_names`.
 */
export const kindOf = ({ name, type }: OwnColumn): ColumnType | undefined =>
  type.startsWith("json") && name.endsWith("_names")
    ? "string"
    : TYPES.find(([types]) => types.test(type))?.[1];

/** The words of `status = ANY (ARRAY['open'::text, 'done'::text])` and of `kind = 'daily'`. */
const wordsIn = (text: string): string[] =>
  [...text.matchAll(/(?<![<>!])= (?:ANY \(+ARRAY\[([^\]]*)\]|('(?:[^']|'')*'))/g)].flatMap(
    ([, list, one]) =>
      [...(list ?? one ?? "").matchAll(/'((?:[^']|'')*)'/g)].map(([, word = ""]) =>
        word.replaceAll("''", "'")
      )
  );

/** The words the table's rules leave a column; none when any will do. */
export function wordsFor({ rules }: OwnTable, { name, labels }: OwnColumn): string[] {
  if (labels.length) return labels;
  const words = rules
    .filter(({ kind, columns }) => kind === "check" && columns.join() === name)
    .map(({ text }) => wordsIn(text));
  return [...new Set(words.find((list) => list.length > 0))];
}

/**
 * Gives a column that says nothing the words of its namesake: a history keeps
 * the `kind` of what it is about, and only that table says which there are.
 * Not when two tables use one name for different things.
 */
export function shareWords(tables: OwnTable[]): void {
  const all = tables.flatMap((table) =>
    table.columns
      .filter((column) => kindOf(column) === "string")
      .map((column) => ({ column, words: wordsFor(table, column) }))
  );
  for (const { column } of all.filter(({ words }) => !words.length)) {
    const namesakes = all.filter((one) => one.words.length && one.column.name === column.name);
    const [words, ...others] = new Set(namesakes.map((one) => one.words.join("\n")));
    if (words && !others.length) column.labels = words.split("\n");
  }
}

/** `null` in these says the row is live: a made-up date there would hide it. */
const GONE =
  /error|failure|duplicate|deleted|archived|cancel|void|revoked|supersed|removed|closed|declined|dismiss|retired|paused|excus/;
/** Names something kept elsewhere, such as a photo: a made-up one leads nowhere. */
const KEY = /_keys?$/;

/** Whether a row without this column is the ordinary one. */
const leftOut = ({ name: own, rules }: OwnTable, { name, nullable }: OwnColumn): boolean =>
  nullable &&
  (GONE.test(name) ||
    KEY.test(name) ||
    rules.some(({ to, columns }) => to === own && columns.includes(name)));

const isAlone = ({ kind, columns }: OwnRule, name: string): boolean =>
  (kind === "primary" || kind === "unique") && columns.join() === name;

/** The table as the made-up world is told of it. */
export function shapeOf(table: OwnTable): TableShape {
  const columns = table.columns.flatMap((column): TableColumn[] => {
    const { name, nullable } = column;
    const type = kindOf(column);
    if (!type || leftOut(table, column)) return [];
    const oneOf = wordsFor(table, column);
    return [
      {
        name,
        type,
        nullable,
        ...(oneOf.length ? { oneOf } : {}),
        ...(table.rules.some((rule) => isAlone(rule, name)) ? { unique: true } : {})
      }
    ];
  });
  const asked = new Set(columns.map(({ name }) => name));
  const references = table.rules.flatMap(({ columns: on, to, toColumns }) =>
    to && to !== table.name
      ? on.map((column, i) => ({ column, table: to, toColumn: toColumns[i] ?? column }))
      : []
  );
  const key = table.rules.find(({ kind }) => kind === "primary")?.columns ?? [];
  return {
    name: table.name,
    columns,
    primaryKey: key.filter((name) => asked.has(name)),
    references: references.filter(({ column }) => asked.has(column))
  };
}
