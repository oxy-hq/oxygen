/**
 * `information_schema`, where an app asks which tables are there before it
 * reads them. Whatever it looks for is there: all that is read is made up.
 */

import { seedOf } from "./chance.js";
import type { UsesByColumn } from "./column-uses.js";
import type { Database } from "./database.js";

export const isCatalogue = (table: string): boolean => /^information_schema\./i.test(table);

const orNone = (words: string[]) => (words.length ? words : [undefined]);

/** What the database calls a list of the tables and columns `sql` names in quotes, where it does. */
export async function catalogueFor(
  sql: string,
  needed: Set<string>,
  uses: UsesByColumn,
  database: Database
): Promise<string | undefined> {
  const words = (column: string): string[] => [...(uses.get(column)?.words ?? [])];
  const inParts = words("table_name").flatMap((table) =>
    orNone(words("table_schema")).map((schema) => [schema, table])
  );
  const whole = [...sql.matchAll(/'(\w+)\.(\w+)'/g)].map(([, schema, table]) => [schema, table]);
  const tables = [...whole, ...inParts];
  if (!tables.length) return undefined;
  const others = Object.fromEntries([...needed].map((column) => [column, words(column)[0]]));
  const columns = orNone(words("column_name"));
  const rows = tables.flatMap(([table_schema, table_name]) =>
    columns.map((column_name) => ({ ...others, table_schema, table_name, column_name }))
  );
  const shape = Object.fromEntries([...needed].map((column) => [column, "VARCHAR"]));
  const id = `catalogue_${seedOf(sql)}`;
  await database.read(
    `CREATE TABLE IF NOT EXISTS made_up.${id} AS
       SELECT unnest(from_json(?::JSON, ?), max_depth := 2)`,
    [JSON.stringify(rows), JSON.stringify([shape])]
  );
  return id;
}
