/**
 * How a value travels between an app's function and its own tables, by the
 * platform's rule and in the platform's words (`postgres_tx/convert.rs`).
 *
 * A function passes JSON, and Postgres says which type each `$1` has. The
 * platform sends the values that fit that type, refuses every other one before
 * the statement runs, and refuses a result column it cannot carry back.
 * Postgres alone takes more on both sides, so without this rule a function that
 * fails on the platform would work here. What Postgres refuses by itself, such
 * as a number too large for its column, is left to it.
 */

import { REFUSALS } from "@oxy-hq/sdk/testing";
import { asText } from "./json-texts.js";

/** A value after JSON, which is how the platform receives a function's arguments. */
export type Json = null | boolean | number | string | Json[] | { [key: string]: Json };

/** What JSON leaves of a function's arguments: a `Date` is its text, `undefined` is null. */
export const asJson = (values: unknown[]): Json[] => JSON.parse(JSON.stringify(values)) as Json[];

/** What goes into each type, and comes out of it. No value goes into a type that is not here. */
const HOLDS: Array<[types: RegExp, holds: "boolean" | "number" | "string" | "json"]> = [
  [/^bool$/, "boolean"],
  [/^(int2|int4|int8|float4|float8)$/, "number"],
  [/^(text|varchar|bpchar|name|unknown|uuid|timestamptz|timestamp|date|time)$/, "string"],
  [/^jsonb?$/, "json"]
];
const heldBy = (type: string) => HOLDS.find(([types]) => types.test(type))?.[1];

const WHOLE: Spelled = [/^-?\d+$/, "an integer", "a whole JSON number"];
type Spelled = [pattern: RegExp, called: string, needs: string];
/** Values the platform takes in one spelling only, where Postgres would take more. */
const SPELLED: Record<string, Spelled> = {
  int2: WHOLE,
  int4: WHOLE,
  int8: WHOLE,
  uuid: [/^\{?[0-9a-f]{8}(?:-?[0-9a-f]{4}){3}-?[0-9a-f]{12}\}?$/i, "uuid", "a UUID string"],
  timestamptz: [
    /^\d{4}-\d\d-\d\d[Tt ]\d\d:\d\d:\d\d(?:\.\d+)?(?:[Zz]|[+-]\d\d:\d\d)$/,
    "timestamptz",
    "an RFC-3339 timestamp"
  ],
  // A `Z` says nothing in a column without a zone, and every JavaScript date has one.
  timestamp: [
    /^\d{4}-\d\d?-\d\d?[T ]\d\d?:\d\d?:\d\d?(?:\.\d+)?Z?$/,
    "timestamp",
    "an ISO-8601 timestamp without an offset"
  ],
  date: [/^\d{4}-\d\d?-\d\d?$/, "date", "a YYYY-MM-DD date"],
  time: [/^\d\d?:\d\d?:\d\d?(?:\.\d+)?$/, "time", "an HH:MM:SS time"]
};

function shapeOf(value: Json): string {
  if (value === null) return "null";
  if (Array.isArray(value)) return "an array";
  return typeof value === "object" ? "an object" : `a ${typeof value}`;
}

/** What `value` is sent as for `$position` of this type. Throws what the platform answers. */
export function bindValue(value: Json, type: string, position: number): string | null {
  const holds = heldBy(type);
  if (holds && value === null) return null;
  if (!holds || (holds !== "json" && typeof value !== holds)) {
    throw new Error(
      `cannot bind ${shapeOf(value)} to parameter $${position}, which Postgres inferred as ` +
        `\`${type}\`. Bind it as text and let Postgres cast — write ` +
        `\`$${position}::text::${type}\` in the SQL and pass a string.`
    );
  }
  const text = holds === "json" ? JSON.stringify(value) : asText(value);
  const [pattern, called, needs] = SPELLED[type] ?? [];
  if (!pattern || pattern.test(text)) return text;
  throw new Error(`parameter $${position} maps to Postgres \`${called}\`, which needs ${needs}`);
}

/** `2026-12-25 10:00:00.5+00` with a `T`, six digits after the point, and a `Z`. */
function stamped(text: string): string {
  const [, seconds = "", digits = "", utc] = /^(.*?)(?:\.(\d+))?(\+00)?$/.exec(text) ?? [];
  return `${seconds.replace(" ", "T")}.${digits.padEnd(6, "0")}${utc ? "Z" : ""}`;
}

const READERS: Record<string, (text: string) => unknown> = {
  boolean: (text) => text === "t",
  // JSON has no NaN and no infinity.
  number: (text) => (Number.isFinite(Number(text)) ? Number(text) : null),
  string: (text) => text,
  json: JSON.parse
};

/** Reads the column `name` of this type. Throws the platform's refusal when it cannot carry it. */
export function readerFor(name: string, type: string): (text: string) => unknown {
  const reader = type.startsWith("time") ? stamped : READERS[heldBy(type) ?? ""];
  if (reader) return reader;
  const { refusal } = REFUSALS.oltpUnsupportedColumn;
  throw new Error(refusal.replace("{name}", name).replace("{ty}", type));
}
