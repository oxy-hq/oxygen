/**
 * Puts made-up rows into one of the app's own tables.
 *
 * A table has rules that made-up rows know nothing about: a share is at most 1,
 * a month reads `2026-12`, a thing ends after it starts. Postgres is the judge.
 * It names the rule a row breaks, and the columns of that rule are changed to
 * the next value worth trying until it lets the row in. What no change helps is
 * left out, with the rule that refused it.
 */

import { createHash } from "node:crypto";
import type { PGlite } from "@electric-sql/pglite";
import { quoted } from "./database.js";
import { asText } from "./json-texts.js";
import { kindOf, wordsFor } from "./own-tables-rows.js";
import type { OwnColumn, OwnRule, OwnTable } from "./own-tables-shape.js";

/** A row as text, the way Postgres reads it. A column without a value gets its default. */
type TextRow = Record<string, string | null | undefined>;

/** Rows of another table a foreign key may point at: the values of the columns it names. */
export type Parents = ReadonlyMap<OwnRule, Array<Array<string | null>>>;

const hash = (text: string): number => createHash("sha256").update(text).digest().readUInt32BE(0);

/** The same one for the same text. */
export function uuidFor(text: string): string {
  const hex = createHash("sha256").update(text).digest("hex");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-4${hex.slice(13, 16)}-8${hex.slice(17, 20)}-${hex.slice(20, 32)}`;
}

/** The key of a file starts with this in the SDK's test context, which hands out no other. */
const FILES = "customer-app-storage/7e57ed00-0000-4000-8000-000000000001/";
const FILE_KEY = /(?:^|_)(?:storage|attachment|photo|image|file)_key$/;

/** `value` in a spelling the column's type takes. */
function textFor({ name, type, digits, length }: OwnColumn, value: unknown): string | undefined {
  if (value === null || value === undefined) return undefined;
  if (FILE_KEY.test(name)) return FILES + asText(value);
  if (type === "uuid") return uuidFor(asText(value));
  if (type.startsWith("json")) return JSON.stringify([value]);
  if (typeof value !== "number") return asText(value).slice(0, length);
  return digits ? (value % 10 ** digits[0]).toFixed(digits[1]) : String(value);
}

/** A value for a column that needs one and that no made-up row has: a list, a time of day. */
function fillerFor({ type }: OwnColumn, seed: number): string | undefined {
  if (type.startsWith("json")) return "[]";
  if (type.startsWith("_")) return "{}";
  return type === "time" ? `${String(7 + (seed % 14)).padStart(2, "0")}:00:00` : undefined;
}

/** The numbers a rule states, some near them, and one between them. */
function numbersFor({ text }: OwnRule, seed: number): number[] {
  const bounds = [...text.matchAll(/(?<![\w.])-?\d+(?:\.\d+)?(?![\w.])/g)].map(Number);
  if (!bounds.length) return [];
  const [low, high] = [Math.min(...bounds), Math.max(...bounds)];
  const between = low + ((high - low) * (1 + (seed % 98))) / 100;
  return [Math.round(between), between, ...bounds.flatMap((one) => [one, one + 1, one - 1])];
}

/** What else `column` could hold for `rule`'s sake, the most telling first; `undefined`, its default. */
function othersFor(
  table: OwnTable,
  rule: OwnRule,
  column: OwnColumn,
  seed: number
): Array<string | null | undefined> {
  const kind = kindOf(column);
  const words = kind === "string" ? wordsFor(table, column) : [];
  const values: Array<string | null | undefined> = [];
  if (words.length) values.push(...words.map((_, i) => words[(seed + i) % words.length]));
  else if (kind === "boolean") values.push("true", "false");
  else if (kind === "integer" || kind === "number") {
    values.push(...numbersFor(rule, seed).map((one) => textFor(column, one)));
  } else if (column.type.startsWith("json")) values.push("{}");
  if (column.nullable) values.push(null);
  if (column.hasDefault) values.push(undefined);
  return values;
}

const isTime = (column: OwnColumn): boolean => /^date/.test(kindOf(column) ?? "");

/** The days a rule compares, a day apart, from the first on and the other way round. */
function* inTime(names: string[], row: TextRow): Generator<TextRow> {
  const first = names.map((name) => row[name] ?? "9999-12-31").sort()[0] as string;
  if (names.length < 2) return;
  const apart = names.map((_, i) => new Date(Date.parse(first) + i * 86_400_000).toISOString());
  for (const values of [apart, [...apart].reverse()]) {
    yield { ...row, ...Object.fromEntries(names.map((name, i) => [name, values[i]])) };
  }
}

/** Rows that differ from `row` in what `rule` looks at. */
function* variants(table: OwnTable, rule: OwnRule, row: TextRow, seed: number): Generator<TextRow> {
  const columns = table.columns.filter(({ name }) => rule.columns.includes(name));
  const times = columns.filter(isTime).map(({ name }) => name);
  yield* inTime(times, row);
  for (const column of columns) {
    for (const value of othersFor(table, rule, column, seed)) {
      yield { ...row, [column.name]: value };
    }
  }
}

interface Refused {
  rule?: OwnRule;
  message: string;
}

/** How many of a row's broken rules are worked on. */
const RULES_PER_ROW = 6;
/** When none of the first rows fits, the others will not either. */
const ROWS_TO_JUDGE_BY = 6;

const asIs = new Proxy({}, { get: () => (text: string) => text });

const asOne = (key: Array<string | null | undefined>): string => JSON.stringify(key);

export class Filler {
  /** The keys that are there, for each rule that says so. */
  readonly #keys: Map<OwnRule, Set<string>>;

  constructor(
    readonly pg: PGlite,
    readonly table: OwnTable,
    readonly parents: Parents
  ) {
    this.#keys = new Map([...parents].map(([rule, there]) => [rule, new Set(there.map(asOne))]));
  }

  /** Put `rows` in. How many went in, and what refused the others. */
  async fill(rows: Array<Record<string, unknown>>): Promise<{ added: number; refused?: string }> {
    let added = 0;
    let refused: string | undefined;
    for (const [i, row] of rows.entries()) {
      if (i === ROWS_TO_JUDGE_BY && added === 0) break;
      const why = await this.#fit(this.#start(row, i), i);
      if (why) refused ??= why.message;
      else added += 1;
    }
    return { added, refused };
  }

  /** The made-up row as text, pointing at rows that exist, with nothing it needs missing. */
  #start(row: Record<string, unknown>, i: number): TextRow {
    const text: TextRow = {};
    for (const column of this.table.columns) {
      const { name, nullable, hasDefault } = column;
      const own = textFor(column, row[name]);
      if (own !== undefined) text[name] = own;
      else if (!nullable && !hasDefault) text[name] = fillerFor(column, i);
    }
    for (const [rule, there] of this.parents) {
      const { columns } = rule;
      if (this.#keys.get(rule)?.has(asOne(columns.map((name) => text[name])))) continue;
      const key = there[i % there.length];
      columns.forEach((name, at) => {
        text[name] = key?.[at] ?? null;
      });
    }
    return text;
  }

  /** Put one row in, changing what a rule refuses. What refused it in the end, if anything did. */
  async #fit(start: TextRow, i: number): Promise<Refused | undefined> {
    let row = start;
    let refused = await this.#insert(row);
    for (let round = 0; refused?.rule && round < RULES_PER_ROW; round += 1) {
      const { rule } = refused;
      for (const other of variants(this.table, rule, row, hash(`${rule.text}|${i}`))) {
        refused = await this.#insert(other);
        row = other;
        if (refused?.rule !== rule) break;
      }
      if (refused?.rule === rule) return refused;
    }
    return refused;
  }

  async #insert(row: TextRow): Promise<Refused | undefined> {
    const names = Object.keys(row).filter((name) => row[name] !== undefined);
    const places = names.map((_, at) => `$${at + 1}`).join(", ");
    const sql =
      `INSERT INTO ${quoted(this.table.name)} (${names.map(quoted).join(", ")}) ` +
      `VALUES (${places}) ON CONFLICT DO NOTHING`;
    try {
      const values = names.map((name) => row[name]);
      const { affectedRows } = await this.pg.query(sql, values, { serializers: asIs });
      return affectedRows ? undefined : { message: "the row was there already" };
    } catch (cause) {
      const { message, constraint } = cause as { message: string; constraint?: string };
      return { message, rule: this.table.rules.find(({ name }) => name === constraint) };
    }
  }
}
