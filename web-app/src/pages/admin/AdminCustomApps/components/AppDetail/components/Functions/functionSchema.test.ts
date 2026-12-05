import { describe, expect, it } from "vitest";
import { checkRunInput, schemaFields, typeLabel, validateAgainstSchema } from "./functionSchema";

/** What `oxyc publish` writes for a typical `Input`. */
const ORDER = {
  type: "object",
  properties: {
    store: { type: "integer", minimum: 1, description: "Store number." },
    kind: { type: "string", enum: ["pickup", "delivery"] },
    note: { type: ["string", "null"], maxLength: 5 },
    at: { type: "string", format: "date-time" },
    lines: {
      type: "array",
      minItems: 1,
      items: {
        type: "object",
        properties: {
          sku: { type: "string", pattern: "^[A-Z]+$" },
          qty: { type: "number", exclusiveMinimum: 0, multipleOf: 0.5 }
        },
        required: ["sku", "qty"],
        additionalProperties: false
      }
    },
    customer: {
      type: "object",
      properties: { email: { type: "string" } },
      required: ["email"]
    },
    tags: { type: "array", items: { type: "string" }, uniqueItems: true },
    who: { anyOf: [{ type: "string" }, { type: "integer" }] }
  },
  required: ["store", "lines"],
  additionalProperties: false
};

describe("schemaFields", () => {
  it("flattens nested objects and arrays of objects into named rows", () => {
    expect(schemaFields(ORDER)).toEqual([
      { name: "store", type: "integer", required: true, description: "Store number." },
      { name: "kind", type: '"pickup" | "delivery"', required: false, description: undefined },
      { name: "note", type: "string | null", required: false, description: undefined },
      { name: "at", type: "string · date-time", required: false, description: undefined },
      { name: "lines", type: "object[]", required: true, description: undefined },
      { name: "lines[].sku", type: "string", required: true, description: undefined },
      { name: "lines[].qty", type: "number", required: true, description: undefined },
      { name: "customer", type: "object", required: false, description: undefined },
      { name: "customer.email", type: "string", required: true, description: undefined },
      { name: "tags", type: "string[]", required: false, description: undefined },
      { name: "who", type: "string | integer", required: false, description: undefined }
    ]);
  });

  it("shows a non-object root as one value row, and nothing for no schema", () => {
    expect(
      schemaFields({ type: "array", items: { type: "string" }, description: "Names." })
    ).toEqual([{ name: "(value)", type: "string[]", required: true, description: "Names." }]);
    expect(schemaFields(null)).toEqual([]);
    expect(schemaFields({})).toEqual([{ name: "(value)", type: "any", required: true }]);
  });

  it("stops flattening three levels down", () => {
    const deep = (n: number): Record<string, unknown> =>
      n === 0 ? { type: "string" } : { type: "object", properties: { a: deep(n - 1) } };
    expect(schemaFields(deep(5)).map((f) => f.name)).toEqual(["a", "a.a", "a.a.a"]);
  });
});

describe("typeLabel", () => {
  it("abbreviates a long enum and brackets an array of a union", () => {
    expect(typeLabel({ enum: [1, 2, 3, 4, 5] })).toBe("1 | 2 | 3 | 4 | …");
    expect(typeLabel({ type: "array", items: { type: ["string", "null"] } })).toBe(
      "(string | null)[]"
    );
    expect(typeLabel({ const: "v2" })).toBe('"v2"');
    expect(typeLabel(undefined)).toBe("any");
  });
});

describe("validateAgainstSchema", () => {
  const good = { store: 3, kind: "pickup", lines: [{ sku: "AB", qty: 1.5 }] };

  it("accepts a value that fits", () => {
    expect(validateAgainstSchema(ORDER, good)).toEqual([]);
    expect(validateAgainstSchema({}, "anything")).toEqual([]);
  });

  it("names each misfit by path", () => {
    expect(
      validateAgainstSchema(ORDER, {
        store: 0,
        kind: "drone",
        note: "too long",
        lines: [
          { sku: "ab", qty: 0.3 },
          { qty: -1, extra: true }
        ],
        customer: {},
        tags: ["a", "a"],
        who: false,
        surprise: 1
      })
    ).toEqual([
      "store must be at least 1",
      'kind must be one of "pickup", "delivery"',
      "note must be at most 5 characters",
      "lines[0].sku must match ^[A-Z]+$",
      "lines[0].qty must be a multiple of 0.5",
      "lines[1].sku is required",
      "lines[1].qty must be greater than 0",
      "lines[1].extra is not a field this function takes",
      "customer.email is required",
      "tags must not repeat an item",
      "who does not match any of the allowed shapes",
      "surprise is not a field this function takes"
    ]);
  });

  it("checks the root's type, integers, null and required fields", () => {
    expect(validateAgainstSchema(ORDER, [1])).toEqual(["the input must be object"]);
    expect(validateAgainstSchema(ORDER, { ...good, store: 1.5 })).toEqual([
      "store must be an integer"
    ]);
    expect(validateAgainstSchema(ORDER, { ...good, note: null })).toEqual([]);
    expect(validateAgainstSchema(ORDER, { kind: "pickup" })).toEqual([
      "store is required",
      "lines is required"
    ]);
    expect(validateAgainstSchema(ORDER, { ...good, lines: [] })).toEqual([
      "lines must have at least 1 items"
    ]);
  });

  it("reads oneOf as exactly one, and an additionalProperties schema", () => {
    const one = { oneOf: [{ type: "number" }, { type: "integer" }] };
    expect(validateAgainstSchema(one, 1.5)).toEqual([]);
    expect(validateAgainstSchema(one, 2)).toEqual([
      "the input matches more than one allowed shape"
    ]);
    const map = { type: "object", additionalProperties: { type: "boolean" } };
    expect(validateAgainstSchema(map, { a: true, b: "no" })).toEqual(["b must be boolean"]);
  });

  it("caps what it collects", () => {
    const many = Object.fromEntries(Array.from({ length: 50 }, (_, i) => [`f${i}`, 1]));
    expect(
      validateAgainstSchema({ type: "object", additionalProperties: false }, many)
    ).toHaveLength(20);
  });
});

describe("checkRunInput", () => {
  it("sends an empty box as no params unless the schema requires fields", () => {
    expect(checkRunInput("  ", null)).toEqual({ ok: true, input: undefined });
    expect(checkRunInput("", { type: "object" })).toEqual({ ok: true, input: undefined });
    expect(checkRunInput("", ORDER)).toEqual({
      ok: false,
      errors: ["the box is empty, and the input schema requires store, lines"],
      bySchema: true
    });
  });

  it("refuses invalid JSON without an override, and schema misfits with one", () => {
    expect(checkRunInput("{ nope", ORDER)).toEqual({
      ok: false,
      errors: ["the input is not valid JSON"],
      bySchema: false
    });
    expect(checkRunInput('{"store": 1}', ORDER)).toEqual({
      ok: false,
      errors: ["lines is required"],
      bySchema: true
    });
  });

  it("passes JSON through when it fits, or when there is no schema", () => {
    expect(checkRunInput('{"store":3,"lines":[{"sku":"A","qty":1}]}', ORDER)).toEqual({
      ok: true,
      input: { store: 3, lines: [{ sku: "A", qty: 1 }] }
    });
    expect(checkRunInput("[1, 2]", undefined)).toEqual({ ok: true, input: [1, 2] });
  });
});

describe("validateAgainstSchema keyword by keyword", () => {
  const errs = (schema: Record<string, unknown>, value: unknown) =>
    validateAgainstSchema(schema, value);

  it("stops at a type mismatch, naming every allowed type", () => {
    expect(errs({ type: "string", enum: ["a"] }, 1)).toEqual(["the input must be string"]);
    expect(errs({ type: ["string", "integer"] }, true)).toEqual([
      "the input must be string or an integer"
    ]);
    expect(errs({ type: ["string", "null"] }, null)).toEqual([]);
    expect(errs({ type: "number" }, Number.POSITIVE_INFINITY)).toEqual([
      "the input must be number"
    ]);
    expect(errs({ type: "boolean" }, false)).toEqual([]);
    expect(errs({ type: "mystery" }, 1)).toEqual([]);
    expect(errs({ type: 3 }, "x")).toEqual([]);
  });

  it("compares enum and const structurally, and stops after either", () => {
    expect(errs({ enum: [{ a: 1, b: [2] }, "x"] }, { b: [2], a: 1 })).toEqual([]);
    expect(errs({ enum: [1, "x"], minimum: 5 }, 2)).toEqual(['the input must be one of 1, "x"']);
    expect(errs({ const: { a: [1] } }, { a: [1] })).toEqual([]);
    expect(errs({ const: { a: [1] }, minimum: 5 }, { a: [2] })).toEqual([
      'the input must be {"a":[1]}'
    ]);
    expect(errs({ const: null }, null)).toEqual([]);
    expect(errs({ const: 1 }, undefined)).toEqual(["the input must be 1"]);
  });

  it("reads anyOf as at least one and oneOf as exactly one", () => {
    const any = { anyOf: [{ type: "string" }, { type: "integer" }] };
    expect(errs(any, "a")).toEqual([]);
    expect(errs(any, 2)).toEqual([]);
    expect(errs(any, true)).toEqual(["the input does not match any of the allowed shapes"]);
    const one = { oneOf: [{ type: "string" }, { type: "integer" }] };
    expect(errs(one, "a")).toEqual([]);
    expect(errs(one, true)).toEqual(["the input does not match any of the allowed shapes"]);
    expect(errs({ anyOf: [3, { type: "string" }] }, 1)).toEqual([]);
    expect(errs({ anyOf: "no" }, 1)).toEqual([]);
    expect(errs({ x: 1 }, { anyOf: [] })).toEqual([]);
    expect(errs({ anyOf: [] }, 1)).toEqual(["the input does not match any of the allowed shapes"]);
    expect(errs({ oneOf: [] }, 1)).toEqual(["the input does not match any of the allowed shapes"]);
  });

  it("checks string length in code points and a pattern, ignoring a bad pattern", () => {
    expect(errs({ minLength: 2 }, "a")).toEqual(["the input must be at least 2 characters"]);
    expect(errs({ maxLength: 1 }, "ab")).toEqual(["the input must be at most 1 characters"]);
    expect(errs({ maxLength: 1 }, "😀")).toEqual([]);
    expect(errs({ minLength: 2, maxLength: 3 }, "abc")).toEqual([]);
    expect(errs({ minLength: "2" }, "")).toEqual([]);
    expect(errs({ pattern: "^a" }, "ba")).toEqual(["the input must match ^a"]);
    expect(errs({ pattern: "^a" }, "ab")).toEqual([]);
    expect(errs({ pattern: "(" }, "ab")).toEqual([]);
    expect(errs({ pattern: 3 }, "ab")).toEqual([]);
  });

  it("checks every numeric bound", () => {
    expect(errs({ minimum: 2 }, 1)).toEqual(["the input must be at least 2"]);
    expect(errs({ minimum: 2 }, 2)).toEqual([]);
    expect(errs({ maximum: 2 }, 3)).toEqual(["the input must be at most 2"]);
    expect(errs({ maximum: 2 }, 2)).toEqual([]);
    expect(errs({ exclusiveMinimum: 2 }, 2)).toEqual(["the input must be greater than 2"]);
    expect(errs({ exclusiveMinimum: 2 }, 3)).toEqual([]);
    expect(errs({ exclusiveMaximum: 2 }, 2)).toEqual(["the input must be less than 2"]);
    expect(errs({ exclusiveMaximum: 2 }, 1)).toEqual([]);
  });

  it("checks multipleOf, ignoring a step that is not positive", () => {
    expect(errs({ multipleOf: 3 }, 7)).toEqual(["the input must be a multiple of 3"]);
    expect(errs({ multipleOf: 0.1 }, 0.3)).toEqual([]);
    expect(errs({ multipleOf: 0 }, 7)).toEqual([]);
    expect(errs({ multipleOf: -2 }, 7)).toEqual([]);
    expect(errs({ minimum: "2" }, 1)).toEqual([]);
    expect(errs({ minimum: 1, maximum: 0 }, 5)).toEqual(["the input must be at most 0"]);
  });

  it("checks array size, uniqueness and items, ignoring non-schema items", () => {
    expect(errs({ minItems: 2 }, [1])).toEqual(["the input must have at least 2 items"]);
    expect(errs({ maxItems: 1 }, [1, 2])).toEqual(["the input must have at most 1 items"]);
    expect(
      errs({ uniqueItems: true }, [
        { a: 1, b: 2 },
        { b: 2, a: 1 }
      ])
    ).toEqual(["the input must not repeat an item"]);
    expect(errs({ uniqueItems: true }, [1, "1"])).toEqual([]);
    expect(errs({ uniqueItems: false }, [1, 1])).toEqual([]);
    expect(errs({ items: { type: "string" } }, ["a", 2])).toEqual(["[1] must be string"]);
    expect(errs({ items: [{ type: "string" }] }, [2])).toEqual([]);
    expect(errs({}, [undefined, undefined])).toEqual([]);
  });

  it("checks object members against properties, extras and required", () => {
    const schema = {
      properties: { a: { type: "string" }, n: { properties: { b: { type: "integer" } } } },
      required: ["a", 7, "n"]
    };
    expect(errs(schema, { a: "x", n: { b: 1 } })).toEqual([]);
    expect(errs(schema, { n: { b: "q" } })).toEqual(["a is required", "n.b must be an integer"]);
    expect(errs(schema, { a: undefined, n: {} })).toEqual(["a is required", "a must be string"]);
    expect(errs({ properties: { a: 3 } }, { a: 1 })).toEqual([]);
    expect(errs({ additionalProperties: true }, { z: 1 })).toEqual([]);
    expect(errs({ additionalProperties: false, properties: { a: {} } }, { a: 1, z: 1 })).toEqual([
      "z is not a field this function takes"
    ]);
    expect(errs({ properties: { o: { additionalProperties: false } } }, { o: { z: 1 } })).toEqual([
      "o.z is not a field this function takes"
    ]);
    expect(errs({ properties: { o: { required: ["q"] } } }, { o: {} })).toEqual([
      "o.q is required"
    ]);
    expect(errs({ required: "a" }, {})).toEqual([]);
    expect(errs({ properties: "x" }, { a: 1 })).toEqual([]);
  });

  it("stops descending past 32 levels", () => {
    const schema: Record<string, unknown> = {
      type: "object",
      properties: {},
      additionalProperties: false
    };
    let deep: Record<string, unknown> = { z: 1 };
    let node: Record<string, unknown> = schema;
    for (let i = 0; i < 40; i++) {
      const child: Record<string, unknown> = {
        type: "object",
        properties: {},
        additionalProperties: false
      };
      (node.properties as Record<string, unknown>).k = child;
      node = child;
      deep = { k: deep };
    }
    expect(errs(schema, deep)).toEqual([]);
    expect(errs({ items: { type: "string" } }, [[]])).toEqual(["[0] must be string"]);
  });
});
