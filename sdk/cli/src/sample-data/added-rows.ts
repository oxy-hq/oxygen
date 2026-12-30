/**
 * The rows that an app's functions add to Airhouse or to a warehouse.
 *
 * A made-up table never changes, or an answer would depend on what was asked
 * before. So the added rows have a table of their own, with every value as a
 * text, and whoever reads the made-up one gets a view of both.
 */

import { type Database, quoted } from "./database.js";

type AddedRow = Record<string, unknown>;

/** The kind that takes in what one kind of column would cut off: a time of day, or cents. */
const WIDER: Record<string, string> = { DATE: "TIMESTAMP", BIGINT: "DOUBLE", INTEGER: "DOUBLE" };

/** The kind that holds all of `value` as it was added: the column's own when it can. */
function kindFor(value: string, type: string): string {
  const wider = WIDER[type] ?? type;
  return `CASE WHEN count(${value}) > count(TRY_CAST(${value} AS ${wider})) THEN 'VARCHAR'
    WHEN bool_or(CAST(TRY_CAST(${value} AS ${type}) AS VARCHAR) IS DISTINCT FROM ${value})
    THEN '${wider}' ELSE '${type}' END`;
}

export class AddedRows {
  /** What the database calls the rows added to a table, once they are in it. */
  private readonly added = new Map<string, Promise<string>>();

  constructor(private readonly database: Database) {}

  /** Adds rows to the table that SQL calls `name`. All of them have the columns of the first. */
  add(name: string, rows: AddedRow[]): void {
    const key = name.toLowerCase();
    const before = this.added.get(key) ?? Promise.resolve(`added_${this.added.size}`);
    const written = before.then((id) => this.write(id, rows));
    // Whoever reads them next is told what went wrong.
    written.catch(() => undefined);
    this.added.set(key, written);
  }

  private async write(id: string, rows: AddedRow[]): Promise<string> {
    const names = Object.keys(rows[0] ?? {});
    const columns = names.map((name) => `${quoted(name)} VARCHAR`);
    await this.database.run(`CREATE TABLE IF NOT EXISTS made_up.${id} (${columns.join()})`);
    for (const column of columns) {
      await this.database.run(`ALTER TABLE made_up.${id} ADD COLUMN IF NOT EXISTS ${column}`);
    }
    const shape = [Object.fromEntries(names.map((name) => [name, "VARCHAR"]))];
    await this.database.read(
      `INSERT INTO made_up.${id} BY NAME SELECT unnest(from_json(?::JSON, ?), max_depth := 2)`,
      [JSON.stringify(rows), JSON.stringify(shape)]
    );
    return id;
  }

  /** What the database calls a table with the rows of its table `id` and those added to `name`. */
  async with(id: string, name: string): Promise<string> {
    const added = await this.added.get(name.toLowerCase());
    if (!added) return id;
    const { rows } = await this.database.read(
      `SELECT made.column_name, made.column_type, given.column_name
       FROM (DESCRIBE made_up.${id}) made LEFT JOIN (DESCRIBE made_up.${added}) given USING (column_name)`
    );
    const columns = (rows as string[][]).map(([column = "", type = "", given]) => ({
      name: quoted(column),
      type,
      value: given ? quoted(given) : "NULL"
    }));
    const asked = columns.map(({ value, type }) => kindFor(value, type));
    const kinds = await this.database.read(`SELECT ${asked.join()} FROM made_up.${added}`);
    const [kindOf = []] = kinds.rows as string[][];
    const values = columns.map(({ name, value }, at) => `CAST(${value} AS ${kindOf[at]}) ${name}`);
    await this.database.run(
      `CREATE OR REPLACE VIEW made_up.${id}_and_added AS SELECT * FROM made_up.${id}
         UNION ALL BY NAME SELECT ${values.join()} FROM made_up.${added}`
    );
    return `${id}_and_added`;
  }
}
