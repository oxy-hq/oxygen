/**
 * What the tables an app's migrations made look like, read back from Postgres:
 * their columns, their keys, and the words and tables a rule holds them to.
 */

import type { PGlite } from "@electric-sql/pglite";

/** A column as its table declares it. */
export interface OwnColumn {
  name: string;
  /** Postgres's name of the type: `numeric`, `_text`, or `enum`. */
  type: string;
  nullable: boolean;
  hasDefault: boolean;
  /** The words of its enum. */
  labels: string[];
  /** The longest text it holds; `undefined` when any length. */
  length?: number;
  /** A `numeric`'s digits before the point and after it. */
  digits?: [before: number, after: number];
}

/** A rule on the rows, as Postgres writes it down. */
export interface OwnRule {
  name: string;
  kind: "primary" | "unique" | "check" | "foreign";
  columns: string[];
  text: string;
  /** For `foreign`: the table and the columns it names there. */
  to?: string;
  toColumns: string[];
}

export interface OwnTable {
  name: string;
  /** Without the ones Postgres fills itself. */
  columns: OwnColumn[];
  rules: OwnRule[];
}

const COLUMNS = `
  SELECT c.relname AS "table", a.attname AS name, NOT a.attnotnull AS nullable,
    CASE WHEN t.typtype = 'e' THEN 'enum' ELSE t.typname END AS type, a.atttypmod AS typmod,
    d.adbin IS NOT NULL AS "hasDefault",
    ARRAY(SELECT enumlabel::text FROM pg_enum e WHERE e.enumtypid = t.oid ORDER BY enumsortorder)
      AS labels
  FROM pg_class c
  JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped
  JOIN pg_type t ON t.oid = a.atttypid
  LEFT JOIN pg_attrdef d ON d.adrelid = c.oid AND d.adnum = a.attnum
  WHERE c.relnamespace = $1::regnamespace AND c.relkind = 'r'
    AND a.attidentity = '' AND a.attgenerated = ''
    AND COALESCE(pg_get_expr(d.adbin, d.adrelid), '') NOT LIKE 'nextval(%'
  ORDER BY c.relname, a.attnum`;

const names = (keys: string, table: string) => `
  ARRAY(SELECT a.attname::text FROM unnest(${keys}) WITH ORDINALITY AS k(num, at)
    JOIN pg_attribute a ON a.attrelid = ${table} AND a.attnum = k.num ORDER BY k.at)`;

/**
 * A unique index is as much a rule as a constraint, also one that lets a row go
 * without: `WHERE receipt IS NOT NULL`. One with a condition of another kind
 * says little about a single row and is left to Postgres.
 */
const RULES = `
  SELECT c.relname AS "table", r.conname AS name, pg_get_constraintdef(r.oid) AS text,
    CASE r.contype WHEN 'f' THEN 'foreign' ELSE 'check' END AS kind,
    ${names("r.conkey", "r.conrelid")} AS columns,
    f.relname AS "to", ${names("r.confkey", "r.confrelid")} AS "toColumns"
  FROM pg_constraint r JOIN pg_class c ON c.oid = r.conrelid
  LEFT JOIN pg_class f ON f.oid = r.confrelid
  WHERE c.relnamespace = $1::regnamespace AND r.contype IN ('f', 'c')
  UNION ALL
  SELECT c.relname, x.relname, '', CASE WHEN i.indisprimary THEN 'primary' ELSE 'unique' END,
    ${names("i.indkey::int2[]", "c.oid")}, NULL, '{}'
  FROM pg_index i JOIN pg_class c ON c.oid = i.indrelid JOIN pg_class x ON x.oid = i.indexrelid
  WHERE c.relnamespace = $1::regnamespace AND i.indisunique
    AND COALESCE(pg_get_expr(i.indpred, c.oid), '(x IS NOT NULL)') ~ '^\\(\\w+ IS NOT NULL\\)$'
  ORDER BY 1, 2`;

type ColumnRow = OwnColumn & { table: string; typmod: number };

/** `varchar(80)` and `numeric(12, 2)` keep their numbers in one integer, four more than meant. */
function limitsOf({ type, typmod }: ColumnRow): Pick<OwnColumn, "length" | "digits"> {
  if (typmod < 4) return {};
  if (type === "varchar" || type === "bpchar") return { length: typmod - 4 };
  const after = (typmod - 4) & 0x7ff;
  return type === "numeric" ? { digits: [((typmod - 4) >> 16) - after, after] } : {};
}

/** Every table in `schema`. */
export async function tablesIn(pg: PGlite, schema: string): Promise<OwnTable[]> {
  const { rows: columns } = await pg.query<ColumnRow>(COLUMNS, [schema]);
  const { rows: rules } = await pg.query<OwnRule & { table: string }>(RULES, [schema]);
  return [...new Set(columns.map(({ table }) => table))].map((name) => ({
    name,
    columns: columns
      .filter(({ table }) => table === name)
      .map((column) => ({ ...column, ...limitsOf(column) })),
    rules: rules.filter(({ table }) => table === name)
  }));
}
