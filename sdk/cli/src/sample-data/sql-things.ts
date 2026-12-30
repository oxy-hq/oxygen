/** Which things the columns name of tables that only SQL texts tell of. */

import type { TableColumnName } from "./sql-scopes.js";
import { type Named, singular, stemOf, type Things } from "./things.js";

const lastWordOf = (table: string): string => (table.split(".").at(-1) ?? table).toLowerCase();

/** What a table holds many of: `item` of `books.items`. */
export const thingIn = (table: string): string =>
  singular(lastWordOf(table).split("__").at(-1) ?? table);

/** `item` of `item_id`, `item_ref__value` and `line_detail__item_ref`: what the column points at. */
export function pointsTo(column: string): string {
  const parts = column.toLowerCase().split("__");
  const last = parts.length > 1 && /^(value|id|name)$/.test(parts.at(-1) as string) ? -2 : -1;
  return stemOf((parts.at(last) as string).replace(/_ref$/, ""));
}

/** `id`, or the key a loader gives each row, such as `_dlt_id`; not that of the row it was a part of. */
const isPlainKey = ({ column }: TableColumnName): boolean =>
  /^(_(\w+_)?)?(id|guid|uuid|key)$/i.test(column) && !/_(parent|root)_/i.test(column);

/** Is this the key of the table it is in, as `id` or `order_id` of `orders`? */
function isOwnKey({ table, column }: TableColumnName): boolean {
  const name = column.toLowerCase();
  if (isPlainKey({ table, column })) return true;
  const stem = stemOf(name);
  return new RegExp(`(^|_)${stem.replace(/\W/g, "")}(e?s)?$`).test(lastWordOf(table));
}

/** What columns that are held against each other name. */
function thingOf(members: TableColumnName[], things: Things): string {
  for (const { column } of members) {
    const known = things.named(column);
    if (known) return known;
  }
  const own = members.find(isPlainKey) ?? members.find(isOwnKey);
  return own ? thingIn(own.table) : pointsTo(members[0]?.column ?? "");
}

/** The things each table names, by the table's name, told from groups of columns that joins hold together. */
export function namedByJoins(
  groups: Iterable<TableColumnName[]>,
  things: Things
): Map<string, Named[]> {
  const named = new Map<string, Named[]>();
  for (const members of groups) {
    const thing = thingOf(members, things);
    for (const one of members) {
      const primary = isOwnKey(one) && thingIn(one.table) === thing;
      const inTable = named.get(one.table) ?? [];
      inTable.push({ thing, primary, columns: [one.column] });
      named.set(one.table, inTable);
    }
  }
  return named;
}
