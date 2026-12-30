/** SQL texts as the database reads them, whichever of two dialects they are written in. */

import { fromClickHouse, withNamesQuoted } from "./clickhouse-words.js";
import type { DataModel } from "./data-model.js";
import type { Database } from "./database.js";
import { asText } from "./json-texts.js";
import { readsOf, type SqlReads } from "./sql-reads.js";
import type { SqlQuestion } from "./world.js";

/** A text the database could read, and what it reads. */
export interface Understood {
  sql: string;
  reads: SqlReads;
}

const literal = (value: unknown): string => {
  if (value === null || value === undefined) return "NULL";
  if (typeof value === "number" || typeof value === "boolean") return String(value);
  return `'${asText(value).replaceAll("'", "''")}'`;
};

const PLACEHOLDER = /\{\{\s*params\.([a-zA-Z0-9_]+)(\s*\|\s*sqlquote)?\s*\}\}/g;

/** The text with each `{{ params.name }}` written in, as the platform does before it runs it. */
const withParams = (sql: string, params: Record<string, unknown> = {}): string =>
  sql.replace(PLACEHOLDER, (_, name: string, quote?: string) =>
    quote ? literal(params[name]) : asText(params[name] ?? "NULL")
  );

export class SqlTexts {
  constructor(
    private readonly model: DataModel,
    private readonly database: Database
  ) {}

  private async understand(text: string): Promise<Understood | undefined> {
    const sql = withNamesQuoted(text);
    const { statements } = await this.database.parse(sql);
    return statements && { sql, reads: readsOf(statements) };
  }

  /** The first of several ways to write one text that can be read. */
  async firstUnderstood(ways: string[]): Promise<Understood | undefined> {
    for (const way of ways) {
      const understood = await this.understand(way);
      if (understood) return understood;
    }
    return undefined;
  }

  isClickHouse({ database }: SqlQuestion): boolean {
    const { databases, defaultDatabase } = this.model;
    return databases.get(database ?? defaultDatabase ?? "") === "clickhouse";
  }

  /** The text of a question, in the dialect of the database it is meant for. */
  async read(question: SqlQuestion): Promise<Understood> {
    const { sql, params } = question;
    const text = withParams(sql, params).trim().replace(/;\s*$/, "");
    const theirs = fromClickHouse(text);
    const ways = this.isClickHouse(question) ? [theirs, text] : [text, theirs];
    const understood = await this.firstUnderstood(ways);
    if (understood) return understood;
    const { error } = await this.database.parse(withNamesQuoted(ways[0] as string));
    throw new Error(error);
  }
}
