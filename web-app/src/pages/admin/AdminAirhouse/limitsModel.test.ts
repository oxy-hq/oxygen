import { describe, expect, it } from "vitest";
import {
  CLEARED,
  draftOf,
  failureOf,
  formatValue,
  hasOverrides,
  isDirty,
  LIMITS,
  type LimitValues,
  maxFor,
  parseDraft,
  parseField,
  rowsOf,
  type TenantLimits
} from "./limitsModel";

const [conc, timeout, rows] = LIMITS;

const values = (over: Partial<LimitValues> = {}): LimitValues => ({ ...CLEARED, ...over });

const limits = (over: Partial<TenantLimits> = {}): TenantLimits => ({
  tenant: "oxy-ws-1",
  overrides: CLEARED,
  default: values({
    max_concurrent_queries: 16,
    query_timeout_secs: 300,
    max_result_rows: 10_000_000
  }),
  ceiling: values({
    max_concurrent_queries: 256,
    query_timeout_secs: 300,
    max_result_rows: 10_000_000
  }),
  effective: values({
    max_concurrent_queries: 16,
    query_timeout_secs: 300,
    max_result_rows: 10_000_000
  }),
  updated_at: null,
  ...over
});

describe("the bounds are the engine's", () => {
  it("names the three limits with the engine's maximums and the units shown", () => {
    expect(LIMITS.map((l) => [l.key, l.bound, l.unit])).toEqual([
      ["max_concurrent_queries", 10_000, "statements"],
      ["query_timeout_secs", 86_400, "seconds"],
      ["max_result_rows", 1_000_000_000, "rows"]
    ]);
  });
});

describe("parseField", () => {
  it.each([
    [conc, 10_000],
    [timeout, 86_400],
    [rows, 1_000_000_000]
  ])("accepts 1 and the bound, and refuses 0 and bound + 1 (%#)", (spec, bound) => {
    expect(parseField(spec, "1", null)).toEqual({ ok: true, value: 1 });
    expect(parseField(spec, String(bound), null)).toEqual({ ok: true, value: bound });
    expect(parseField(spec, "0", null).ok).toBe(false);
    expect(parseField(spec, String(bound + 1), null).ok).toBe(false);
  });

  it("reads an empty field as no override, whatever whitespace is in it", () => {
    for (const text of ["", "   ", "\t"]) {
      expect(parseField(conc, text, null)).toEqual({ ok: true, value: null });
    }
  });

  it("takes thousands separators, as pasted", () => {
    expect(parseField(conc, "10,000", null)).toEqual({ ok: true, value: 10_000 });
    expect(parseField(rows, " 1 000 ", null)).toEqual({ ok: true, value: 1000 });
  });

  it("refuses anything that is not a whole number, and says so", () => {
    for (const text of ["abc", "1.5", "-1", "1e3", "0x10", "+5", "٣"]) {
      const r = parseField(conc, text, null);
      expect(r, text).toEqual({ ok: false, error: "Whole numbers only." });
    }
  });

  it("says 'at least 1' for zero and how to get the default", () => {
    const r = parseField(conc, "0", null);
    expect(r).toEqual({ ok: false, error: "At least 1. Leave it empty to use the default." });
  });

  it("names the bound it refuses past", () => {
    expect(parseField(timeout, "86401", null)).toEqual({ ok: false, error: "At most 86,400." });
  });

  it("holds to the server's ceiling when that is lower, and says it is this Airhouse's", () => {
    expect(parseField(timeout, "300", 300)).toEqual({ ok: true, value: 300 });
    expect(parseField(timeout, "301", 300)).toEqual({
      ok: false,
      error: "At most 300 on this Airhouse."
    });
  });

  it("ignores a ceiling above the bound", () => {
    expect(parseField(conc, "10001", 50_000)).toEqual({ ok: false, error: "At most 10,000." });
  });

  it("refuses a number too big to be exact rather than rounding it", () => {
    expect(parseField(rows, "99999999999999999999999", null).ok).toBe(false);
  });
});

describe("maxFor", () => {
  it("is the lower of the bound and the ceiling, and the bound when there is no ceiling", () => {
    expect(maxFor(conc, null)).toBe(10_000);
    expect(maxFor(conc, 256)).toBe(256);
    expect(maxFor(conc, 20_000)).toBe(10_000);
    expect(maxFor(conc, 0)).toBe(10_000);
  });
});

describe("parseDraft", () => {
  it("gives the values to send when every field parses, empty ones as null", () => {
    const parsed = parseDraft(
      { max_concurrent_queries: "4", query_timeout_secs: "", max_result_rows: "5,000" },
      limits().ceiling
    );
    expect(parsed.errors).toEqual({});
    expect(parsed.values).toEqual({
      max_concurrent_queries: 4,
      query_timeout_secs: null,
      max_result_rows: 5000
    });
  });

  it("gives no values and the field's error while one field is wrong", () => {
    const parsed = parseDraft(
      { max_concurrent_queries: "999", query_timeout_secs: "x", max_result_rows: "" },
      limits().ceiling
    );
    expect(parsed.values).toBeNull();
    expect(Object.keys(parsed.errors).sort()).toEqual([
      "max_concurrent_queries",
      "query_timeout_secs"
    ]);
    expect(parsed.errors.max_concurrent_queries).toBe("At most 256 on this Airhouse.");
  });

  it("an all-empty draft is the clear payload: three nulls", () => {
    const parsed = parseDraft(draftOf(CLEARED), limits().ceiling);
    expect(parsed.values).toEqual(CLEARED);
    expect(Object.keys(parsed.values ?? {}).sort()).toEqual([
      "max_concurrent_queries",
      "max_result_rows",
      "query_timeout_secs"
    ]);
  });
});

describe("draftOf and isDirty", () => {
  const ceiling = limits().ceiling;
  const stored = values({ max_concurrent_queries: 4, max_result_rows: 500 });

  it("a draft made from the stored override is not dirty", () => {
    expect(isDirty(draftOf(stored), stored, ceiling)).toBe(false);
    expect(isDirty(draftOf(CLEARED), CLEARED, ceiling)).toBe(false);
  });

  it("writes an override as text and none as empty", () => {
    expect(draftOf(stored)).toEqual({
      max_concurrent_queries: "4",
      query_timeout_secs: "",
      max_result_rows: "500"
    });
  });

  it("is dirty after any change, including emptying a field", () => {
    expect(isDirty({ ...draftOf(stored), max_concurrent_queries: "5" }, stored, ceiling)).toBe(
      true
    );
    expect(isDirty({ ...draftOf(stored), max_concurrent_queries: "" }, stored, ceiling)).toBe(true);
    expect(isDirty({ ...draftOf(stored), query_timeout_secs: "60" }, stored, ceiling)).toBe(true);
  });

  it("is clean when the text differs but the value does not", () => {
    expect(isDirty({ ...draftOf(stored), max_concurrent_queries: " 4 " }, stored, ceiling)).toBe(
      false
    );
    expect(isDirty({ ...draftOf(stored), max_result_rows: "5,00" }, stored, ceiling)).toBe(false);
  });

  it("is dirty while a field does not parse, so the form does not look saved", () => {
    expect(isDirty({ ...draftOf(stored), max_concurrent_queries: "x" }, stored, ceiling)).toBe(
      true
    );
  });
});

describe("rowsOf", () => {
  it("marks a limit with an override as an override and the rest as the default", () => {
    const l = limits({
      overrides: values({ max_concurrent_queries: 2 }),
      effective: values({
        max_concurrent_queries: 2,
        query_timeout_secs: 300,
        max_result_rows: 10_000_000
      })
    });
    expect(rowsOf(l).map((r) => [r.spec.key, r.effective, r.source])).toEqual([
      ["max_concurrent_queries", 2, "override"],
      ["query_timeout_secs", 300, "default"],
      ["max_result_rows", 10_000_000, "default"]
    ]);
    expect(hasOverrides(l)).toBe(true);
    expect(hasOverrides(limits())).toBe(false);
  });

  it("carries an unlimited effective value as null", () => {
    const l = limits({ effective: CLEARED });
    expect(rowsOf(l).every((r) => r.effective === null)).toBe(true);
  });
});

describe("formatValue", () => {
  it("shows the number with its unit, grouped, or unlimited", () => {
    expect(formatValue(10_000_000, "rows")).toBe("10,000,000 rows");
    expect(formatValue(300, "seconds")).toBe("300 seconds");
    expect(formatValue(null, "rows")).toBe("unlimited");
  });
});

describe("failureOf", () => {
  it("tells an old engine from a bad value from an engine that is down", () => {
    expect(failureOf(501)).toBe("no-route");
    expect(failureOf(400)).toBe("invalid");
    expect(failureOf(502)).toBe("unreachable");
    expect(failureOf(503)).toBe("not-configured");
    expect(failureOf(404)).toBe("no-tenant");
    expect(failureOf(409)).toBe("removing");
    expect(failureOf(500)).toBe("other");
    expect(failureOf(undefined)).toBe("other");
  });
});
