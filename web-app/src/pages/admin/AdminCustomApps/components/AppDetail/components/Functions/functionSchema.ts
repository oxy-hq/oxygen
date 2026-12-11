/**
 * A function's `inputSchema` / `outputSchema` as the console reads them: a field
 * table, and a check of Run now's input before it is sent.
 *
 * The schemas are a SUBSET of JSON Schema 2020-12, refused at publish otherwise
 * (`crates/custom-apps/core/src/bundles/function_schema.rs`, mirrored for
 * `oxyc` by `sdk/typescript/src/custom-app/function-schema.ts`): no `$ref`, so a
 * schema is a finite tree this walks directly. The keywords read here are that
 * subset's; `format` is an annotation, as 2020-12 makes it, and is shown but not
 * asserted. web-app has no JSON Schema validator in its dependencies, and the
 * subset is small enough not to want one.
 */

export type JsonSchema = Record<string, unknown>;

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);

const schemaOf = (value: unknown): JsonSchema | undefined => (isRecord(value) ? value : undefined);

// ── Field table ─────────────────────────────────────────────────────────────

/** One row of the table: a field, flattened to a path. */
export interface SchemaField {
  /** `store`, `customer.email`, `lines[].qty`; `(value)` for a non-object root. */
  name: string;
  /** A compact type: `integer`, `string · date-time`, `"a" | "b"`, `string[]`. */
  type: string;
  required: boolean;
  description?: string;
}

/** How deep nested objects are flattened into rows before stopping. */
const FIELD_DEPTH = 3;

/** At most this many enum values are spelled out. */
const ENUM_SHOWN = 4;

/** A schema's type, as one short label. */
export function typeLabel(schema: JsonSchema | undefined): string {
  if (!schema) return "any";
  if (Array.isArray(schema.enum)) {
    const shown = schema.enum.slice(0, ENUM_SHOWN).map((v) => JSON.stringify(v));
    return schema.enum.length > ENUM_SHOWN ? `${shown.join(" | ")} | …` : shown.join(" | ");
  }
  if ("const" in schema) return JSON.stringify(schema.const);
  const branches = Array.isArray(schema.anyOf)
    ? schema.anyOf
    : Array.isArray(schema.oneOf)
      ? schema.oneOf
      : undefined;
  if (branches) return branches.map((b) => typeLabel(schemaOf(b))).join(" | ");
  const types = Array.isArray(schema.type)
    ? (schema.type as unknown[]).filter((t): t is string => typeof t === "string")
    : typeof schema.type === "string"
      ? [schema.type]
      : [];
  if (types.length === 0) return "any";
  const labels = types.map((t) => {
    if (t === "array") {
      const item = typeLabel(schemaOf(schema.items));
      return item.includes(" | ") ? `(${item})[]` : `${item}[]`;
    }
    if (t === "string" && typeof schema.format === "string") return `string · ${schema.format}`;
    return t;
  });
  return labels.join(" | ");
}

/** The object schema whose fields a row's children are, if any. */
function objectFields(schema: JsonSchema): JsonSchema | undefined {
  if (isRecord(schema.properties)) return schema;
  const items = schemaOf(schema.items);
  if (items && isRecord(items.properties)) return items;
  return undefined;
}

/**
 * The rows a schema shows: each property, its nested properties under a dotted
 * path (an array of objects as `name[].field`), to {@link FIELD_DEPTH} levels.
 * A root that is not an object with fields is one `(value)` row.
 */
export function schemaFields(schema: JsonSchema | null | undefined): SchemaField[] {
  if (!schema) return [];
  if (!isRecord(schema.properties)) {
    return [
      {
        name: "(value)",
        type: typeLabel(schema),
        required: true,
        description: typeof schema.description === "string" ? schema.description : undefined
      }
    ];
  }
  const rows: SchemaField[] = [];
  const visit = (object: JsonSchema, prefix: string, depth: number) => {
    const required = Array.isArray(object.required) ? object.required : [];
    for (const [name, raw] of Object.entries(object.properties as Record<string, unknown>)) {
      const field = schemaOf(raw) ?? {};
      const path = `${prefix}${name}`;
      rows.push({
        name: path,
        type: typeLabel(field),
        required: required.includes(name),
        description: typeof field.description === "string" ? field.description : undefined
      });
      const nested = objectFields(field);
      if (nested && depth < FIELD_DEPTH) {
        visit(nested, nested === field ? `${path}.` : `${path}[].`, depth + 1);
      }
    }
  };
  visit(schema, "", 1);
  return rows;
}

// ── Checking Run now's input ────────────────────────────────────────────────

/** One reason a value does not fit, already a sentence. */
export type SchemaError = string;

/** Stop collecting past this many: the panel shows the first few. */
const MAX_ERRORS = 20;

/** Depth guard; a published schema is at most 12 deep, a value may be deeper. */
const MAX_DEPTH = 32;

/** Stable JSON, keys sorted, for `enum` / `const` / `uniqueItems` equality. */
function canonical(value: unknown): string {
  if (Array.isArray(value)) return `[${value.map(canonical).join(",")}]`;
  if (isRecord(value)) {
    const keys = Object.keys(value).sort();
    return `{${keys.map((k) => `${JSON.stringify(k)}:${canonical(value[k])}`).join(",")}}`;
  }
  return JSON.stringify(value) ?? "null";
}

function hasType(type: string, value: unknown): boolean {
  switch (type) {
    case "object":
      return isRecord(value);
    case "array":
      return Array.isArray(value);
    case "string":
      return typeof value === "string";
    case "boolean":
      return typeof value === "boolean";
    case "null":
      return value === null;
    case "number":
      return typeof value === "number" && Number.isFinite(value);
    case "integer":
      return typeof value === "number" && Number.isInteger(value);
    default:
      return true;
  }
}

const where = (path: string): string => (path === "" ? "the input" : path);

const num = (value: unknown): number | undefined =>
  typeof value === "number" && Number.isFinite(value) ? value : undefined;

/**
 * Every way `value` does not fit `schema` (up to {@link MAX_ERRORS}), each a
 * sentence naming where: `lines[0].qty must be at least 1`. Empty when it fits.
 */
export function validateAgainstSchema(schema: JsonSchema, value: unknown): SchemaError[] {
  const errors: SchemaError[] = [];
  check(schema, value, "", 0, errors);
  return errors.slice(0, MAX_ERRORS);
}

/** What every keyword check reads: the value, where it is, and where errors go. */
interface CheckCtx {
  schema: JsonSchema;
  value: unknown;
  path: string;
  depth: number;
  out: SchemaError[];
  push: (message: string) => void;
}

/** A keyword check that returns true when nothing else about the value is worth saying. */
type Gate = (ctx: CheckCtx) => boolean;

/** A numeric limit: its keyword, when `actual` breaches `limit`, and what to say. */
type Bound = [
  keyword: string,
  breached: (actual: number, limit: number) => boolean,
  message: (limit: number) => string
];

const LENGTH_BOUNDS: Bound[] = [
  ["minLength", (n, l) => n < l, (l) => `must be at least ${l} characters`],
  ["maxLength", (n, l) => n > l, (l) => `must be at most ${l} characters`]
];

const VALUE_BOUNDS: Bound[] = [
  ["minimum", (n, l) => n < l, (l) => `must be at least ${l}`],
  ["maximum", (n, l) => n > l, (l) => `must be at most ${l}`],
  ["exclusiveMinimum", (n, l) => n <= l, (l) => `must be greater than ${l}`],
  ["exclusiveMaximum", (n, l) => n >= l, (l) => `must be less than ${l}`]
];

const ITEM_BOUNDS: Bound[] = [
  ["minItems", (n, l) => n < l, (l) => `must have at least ${l} items`],
  ["maxItems", (n, l) => n > l, (l) => `must have at most ${l} items`]
];

function applyBounds(ctx: CheckCtx, actual: number, bounds: Bound[]) {
  for (const [keyword, breached, message] of bounds) {
    const limit = num(ctx.schema[keyword]);
    if (limit !== undefined && breached(actual, limit)) ctx.push(message(limit));
  }
}

const typesOf = (schema: JsonSchema): string[] | undefined => {
  if (Array.isArray(schema.type)) return schema.type as string[];
  return typeof schema.type === "string" ? [schema.type] : undefined;
};

const gateType: Gate = ({ schema, value, push }) => {
  const types = typesOf(schema);
  if (!types || types.some((t) => hasType(t, value))) return false;
  push(`must be ${types.map((t) => (t === "integer" ? "an integer" : t)).join(" or ")}`);
  return true;
};

const gateEnum: Gate = ({ schema, value, push }) => {
  if (!Array.isArray(schema.enum) || schema.enum.some((v) => canonical(v) === canonical(value))) {
    return false;
  }
  push(`must be one of ${schema.enum.map((v) => JSON.stringify(v)).join(", ")}`);
  return true;
};

const gateConst: Gate = ({ schema, value, push }) => {
  if (!("const" in schema) || canonical(schema.const) === canonical(value)) return false;
  push(`must be ${JSON.stringify(schema.const)}`);
  return true;
};

const NO_SHAPE = "does not match any of the allowed shapes";

/** What each combinator says about how many branches fit, if it objects. */
const COMBINATORS: Array<
  [key: "anyOf" | "oneOf", objection: (fits: number) => string | undefined]
> = [
  ["anyOf", (fits) => (fits === 0 ? NO_SHAPE : undefined)],
  [
    "oneOf",
    (fits) => {
      if (fits === 0) return NO_SHAPE;
      return fits === 1 ? undefined : "matches more than one allowed shape";
    }
  ]
];

function checkCombinators(ctx: CheckCtx) {
  for (const [key, objection] of COMBINATORS) {
    const branches = ctx.schema[key];
    if (!Array.isArray(branches)) continue;
    const fits = branches.filter((b) => {
      const scratch: SchemaError[] = [];
      check(schemaOf(b) ?? {}, ctx.value, ctx.path, ctx.depth + 1, scratch);
      return scratch.length === 0;
    }).length;
    const message = objection(fits);
    if (message) ctx.push(message);
  }
}

/** The pattern, or nothing when it does not compile: publish checks it, not this. */
function compilePattern(pattern: string): RegExp | undefined {
  try {
    return new RegExp(pattern, "u");
  } catch {
    return undefined;
  }
}

function checkString(ctx: CheckCtx, value: string) {
  // JSON Schema counts a string's length in code points, which is exactly what
  // spreading a string yields — not graphemes, and not UTF-16 units.
  // oxlint-disable-next-line typescript/no-misused-spread -- code points are the spec's unit here
  applyBounds(ctx, [...value].length, LENGTH_BOUNDS);
  const { pattern } = ctx.schema;
  if (typeof pattern === "string" && compilePattern(pattern)?.test(value) === false) {
    ctx.push(`must match ${pattern}`);
  }
}

function checkNumber(ctx: CheckCtx, value: number) {
  applyBounds(ctx, value, VALUE_BOUNDS);
  const step = num(ctx.schema.multipleOf);
  if (step === undefined || step <= 0) return;
  const ratio = value / step;
  if (Math.abs(ratio - Math.round(ratio)) > 1e-9) ctx.push(`must be a multiple of ${step}`);
}

function checkArray(ctx: CheckCtx, value: unknown[]) {
  applyBounds(ctx, value.length, ITEM_BOUNDS);
  if (ctx.schema.uniqueItems === true && new Set(value.map(canonical)).size !== value.length) {
    ctx.push("must not repeat an item");
  }
  const items = schemaOf(ctx.schema.items);
  if (!items) return;
  for (const [i, item] of value.entries()) {
    check(items, item, `${ctx.path}[${i}]`, ctx.depth + 1, ctx.out);
  }
}

function checkMember(ctx: CheckCtx, prefix: string, name: string, member: unknown) {
  const { schema, depth, out } = ctx;
  const properties = isRecord(schema.properties) ? schema.properties : {};
  const declared = schemaOf(properties[name]);
  if (declared) return check(declared, member, `${prefix}${name}`, depth + 1, out);
  if (schema.additionalProperties === false) {
    return void out.push(`${prefix}${name} is not a field this function takes`);
  }
  const extra = schemaOf(schema.additionalProperties);
  if (extra) check(extra, member, `${prefix}${name}`, depth + 1, out);
}

function checkObject(ctx: CheckCtx, value: Record<string, unknown>) {
  const prefix = ctx.path === "" ? "" : `${ctx.path}.`;
  const required = Array.isArray(ctx.schema.required) ? ctx.schema.required : [];
  for (const name of required) {
    if (typeof name === "string" && value[name] === undefined) {
      ctx.out.push(`${prefix}${name} is required`);
    }
  }
  for (const [name, member] of Object.entries(value)) checkMember(ctx, prefix, name, member);
}

/** Keyword checks that decide whether the rest of the schema applies, in order. */
const GATES: Gate[] = [gateType, gateEnum, gateConst];

function checkByKind(ctx: CheckCtx) {
  const { value } = ctx;
  if (typeof value === "string") checkString(ctx, value);
  else if (typeof value === "number") checkNumber(ctx, value);
  else if (Array.isArray(value)) checkArray(ctx, value);
  else if (isRecord(value)) checkObject(ctx, value);
}

function check(
  schema: JsonSchema,
  value: unknown,
  path: string,
  depth: number,
  out: SchemaError[]
) {
  if (out.length >= MAX_ERRORS || depth > MAX_DEPTH) return;
  const at = where(path);
  const ctx: CheckCtx = { schema, value, path, depth, out, push: (m) => out.push(`${at} ${m}`) };
  if (GATES.some((gate) => gate(ctx))) return;
  checkCombinators(ctx);
  checkByKind(ctx);
}

/**
 * What Run now does with the box: send `input`, or show `errors` instead.
 * `bySchema` failures may be overridden (the schema is advisory at run time);
 * invalid JSON may not, since there is nothing to send.
 */
export type RunInputCheck =
  | { ok: true; input: unknown }
  | { ok: false; errors: SchemaError[]; bySchema: boolean };

/**
 * The params box, parsed and checked against the input schema.
 *
 * Empty sends no params. With a schema whose root requires fields that is
 * refused too, naming them: the function would receive none of them.
 */
export function checkRunInput(text: string, schema: JsonSchema | null | undefined): RunInputCheck {
  const trimmed = text.trim();
  if (trimmed === "") {
    const required = schema && Array.isArray(schema.required) ? schema.required : [];
    if (required.length === 0) return { ok: true, input: undefined };
    return {
      ok: false,
      errors: [
        `the box is empty, and the input schema requires ${required.map(String).join(", ")}`
      ],
      bySchema: true
    };
  }
  let input: unknown;
  try {
    input = JSON.parse(trimmed);
  } catch {
    return { ok: false, errors: ["the input is not valid JSON"], bySchema: false };
  }
  if (!schema) return { ok: true, input };
  const errors = validateAgainstSchema(schema, input);
  return errors.length === 0 ? { ok: true, input } : { ok: false, errors, bySchema: true };
}
