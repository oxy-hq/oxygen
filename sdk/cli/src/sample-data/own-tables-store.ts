/**
 * Postgres in memory, reached the way the platform reaches an app's own store:
 * a statement is prepared, its arguments are bound by the platform's rule
 * (`bind.ts`), and what goes wrong is said in the platform's words
 * (`postgres_tx/mod.rs`).
 *
 * There is one connection here and one per transaction there. So transactions
 * take turns, and a single statement a handler sends while its own transaction
 * is open runs inside it.
 */

import type { PGlite } from "@electric-sql/pglite";
import { loadTool, PGLITE } from "../local-app/tools.js";
import { asJson, bindValue, readerFor } from "./bind.js";
import { quoted } from "./database.js";

interface PostgresError {
  message: string;
  code?: string;
  detail?: string;
  hint?: string;
}

/** `query failed: [SQLSTATE] message — detail (hint: …)`, then the statement. */
function failed(sql: string, { message, code, detail, hint }: PostgresError): Error {
  const parts = [code ? `[${code}] ` : "", message];
  if (detail) parts.push(` — ${detail}`);
  if (hint) parts.push(` (hint: ${hint})`);
  return new Error(`query failed: ${parts.join("")}\nSQL: ${sql}`);
}

const ABORTED =
  "an earlier statement failed and aborted this transaction, so committing would " +
  "silently persist nothing. The transaction has been rolled back. Let the error " +
  "propagate out of the callback instead of catching it, or roll back deliberately.";

/** Postgres itself said no, which ends the transaction the statement was in. */
class Rejected extends Error {}

export interface Ran {
  rows: Array<Record<string, unknown>>;
  /** How many rows the statement changed, or read. */
  changed: number;
}

const asIs = (text: string): string => text;

export class Store {
  readonly #types = new Map<number, string>();
  /** Done when whoever has the connection now lets go of it. */
  #turn: Promise<void> = Promise.resolve();

  private constructor(readonly pg: PGlite) {}

  /** An empty one, whose unqualified names are in `schema`. */
  static async open(schema: string): Promise<Store> {
    const { PGlite } = await loadTool<typeof import("@electric-sql/pglite")>(PGLITE);
    const pg = await PGlite.create();
    await pg.exec(
      `CREATE SCHEMA ${quoted(schema)}; SET search_path TO ${quoted(schema)}; SET TIME ZONE 'UTC'`
    );
    return new Store(pg);
  }

  /** Waits for the connection, in the order they came. Gives back how to let go of it. */
  async turn(): Promise<() => void> {
    const before = this.#turn;
    let leave = (): void => undefined;
    this.#turn = new Promise((done) => {
      leave = done;
    });
    await before;
    return leave;
  }

  /** Prepare, bind, run: one statement on the connection. */
  async run(sql: string, params: unknown[], reads: boolean): Promise<Ran> {
    const { queryParams, resultFields } = await rejecting(sql, () => this.pg.describeQuery(sql));
    if (queryParams.length !== params.length) {
      const says = `takes ${queryParams.length} parameter(s) but ${params.length} were passed`;
      throw failed(sql, { message: `this statement ${says}` });
    }
    const types = await this.#typesOf(queryParams);
    const sent = asJson(params).map((value, i) => bindValue(value, types[i] as string, i + 1));
    const back = reads ? await this.#typesOf(resultFields) : [];
    const readers = back.map((type, i) => readerFor(resultFields[i]?.name ?? "", type));
    const texts = Object.fromEntries(
      [...queryParams, ...resultFields].map(({ dataTypeID }) => [dataTypeID, asIs])
    );
    const options = { rowMode: "array" as const, parsers: texts, serializers: texts };
    const got = await rejecting(sql, () => this.pg.query<Array<string | null>>(sql, sent, options));
    // It answers at once, so a handler that asks in a loop would never let its time run out.
    await new Promise(setImmediate);
    const read = (text: string | null, i: number) => (text === null ? null : readers[i]?.(text));
    const rows = reads
      ? got.rows.map((row) =>
          Object.fromEntries(row.map((text, i) => [resultFields[i]?.name, read(text, i)]))
        )
      : [];
    // Postgres counts the rows a statement read when it changed none.
    return { rows, changed: got.affectedRows || got.rows.length };
  }

  /** Types as the platform names them: `int4`, `_text`, `app_shop.mood`. */
  async #typesOf(fields: Array<{ dataTypeID: number }>): Promise<string[]> {
    const ids = fields.map(({ dataTypeID }) => dataTypeID);
    const unknown = ids.filter((id) => !this.#types.has(id));
    if (unknown.length) {
      const { rows } = await this.pg.query<{ oid: number; name: string }>(
        `SELECT t.oid, CASE WHEN n.nspname IN ('public', 'pg_catalog') THEN ''
           ELSE n.nspname || '.' END || t.typname AS name
         FROM pg_type t JOIN pg_namespace n ON n.oid = t.typnamespace WHERE t.oid = ANY($1)`,
        [unknown]
      );
      for (const { oid, name } of rows) this.#types.set(oid, name);
    }
    return ids.map((id) => this.#types.get(id) ?? "unknown");
  }

  /** Close it, once whoever holds the connection has let go. */
  async close(): Promise<void> {
    await this.turn();
    await this.pg.close();
  }
}

async function rejecting<T>(sql: string, ask: () => Promise<T>): Promise<T> {
  try {
    return await ask();
  } catch (cause) {
    throw new Rejected(failed(sql, cause as PostgresError).message);
  }
}

/** The store as one run of a function holds it: for a transaction, or for one statement at a time. */
export class Connection {
  /** Lets go of the store; there while a transaction is open. */
  #leave?: () => void;
  /** The statement that ended the open transaction. */
  #wrong?: string;
  #over = false;

  constructor(private readonly store: Store) {}

  async #turn(): Promise<() => void> {
    const leave = await this.store.turn();
    if (!this.#over) return leave;
    leave();
    throw new Error("the run of this function is over");
  }

  /** Run a statement, in the transaction when one is open. */
  async run(sql: string, params: unknown[], reads: boolean): Promise<Ran> {
    const leave = this.#leave ? undefined : await this.#turn();
    try {
      return await this.store.run(sql, params, reads);
    } catch (cause) {
      if (this.#leave && cause instanceof Rejected) this.#wrong ??= sql;
      throw cause;
    } finally {
      leave?.();
    }
  }

  async begin(): Promise<void> {
    if (this.#leave) {
      throw new Error(
        "a transaction is open already. On this machine an app's tables have one " +
          "connection, so a transaction cannot be opened inside another"
      );
    }
    this.#leave = await this.#turn();
    this.#wrong = undefined;
    await this.store.pg.exec("BEGIN");
  }

  /** End the open transaction. Rejects when it cannot be kept. */
  async end(how: "COMMIT" | "ROLLBACK"): Promise<void> {
    const leave = this.#leave;
    if (!leave) return;
    this.#leave = undefined;
    const isKept = how === "COMMIT" && this.#wrong === undefined;
    try {
      await this.store.pg.exec(isKept ? "COMMIT" : "ROLLBACK");
    } catch (cause) {
      // A rule checked at the end, such as a deferred foreign key.
      throw failed(how, cause as PostgresError);
    } finally {
      leave();
    }
    if (how === "COMMIT" && !isKept) throw failed(this.#wrong ?? "", { message: ABORTED });
  }

  /** The run is over: roll back what it left open, and do nothing more for it. */
  async release(): Promise<void> {
    this.#over = true;
    await this.end("ROLLBACK");
  }
}
