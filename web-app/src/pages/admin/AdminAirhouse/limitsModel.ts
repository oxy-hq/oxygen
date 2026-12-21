/**
 * A tenant's query limits, as the console reads and edits them: the three the engine
 * enforces, the bounds it refuses past, and what the panel says for each state.
 *
 * Pure: no React, no clock. The bounds are the engine's (`MAX_*_BOUND` in
 * `airhouse-controlplane`'s `tenant_limits.rs`); the server checks them again before it
 * sends, and the engine's own refusal (it also knows its deployment's ceiling) still
 * comes through.
 */

export type LimitKey = "max_concurrent_queries" | "query_timeout_secs" | "max_result_rows";

/** One value per limit. `null` is "no override" in an override, and "unlimited" elsewhere. */
export type LimitValues = Record<LimitKey, number | null>;

/** What `GET` and `PUT /admin/workspaces/{id}/airhouse/limits` answer. */
export interface TenantLimits {
  tenant: string;
  /** What is set for this tenant; `null` where there is no override. */
  overrides: LimitValues;
  /** What applies with no override, on the server that answered. */
  default: LimitValues;
  /** The most an override may raise a limit to; `null` is no ceiling. */
  ceiling: LimitValues;
  /** What the tenant's statements run under now. */
  effective: LimitValues;
  updated_at: string | null;
}

export interface LimitSpec {
  key: LimitKey;
  label: string;
  /** The unit, as the field and the panel show it. */
  unit: string;
  /** The largest an override may name, whatever the server allows. */
  bound: number;
}

export const LIMITS: readonly LimitSpec[] = [
  {
    key: "max_concurrent_queries",
    label: "Concurrent statements",
    unit: "statements",
    bound: 10_000
  },
  { key: "query_timeout_secs", label: "Statement timeout", unit: "seconds", bound: 86_400 },
  { key: "max_result_rows", label: "Result size", unit: "rows", bound: 1_000_000_000 }
];

export const NO_ROUTE_COPY = "This Airhouse version has no per-tenant limits.";

export const APPLIES_COPY =
  "Applies to new statements within about 15 seconds. Running statements keep the limits they started with.";

/** Every override cleared: the body of a "Clear overrides". */
export const CLEARED: LimitValues = {
  max_concurrent_queries: null,
  query_timeout_secs: null,
  max_result_rows: null
};

const number = new Intl.NumberFormat("en-US");

/** `1,000 rows`, or `unlimited` for a limit with none. */
export function formatValue(value: number | null, unit: string): string {
  return value === null ? "unlimited" : `${number.format(value)} ${unit}`;
}

export type Source = "override" | "default";

export interface LimitRow {
  spec: LimitSpec;
  /** What the tenant runs under now. */
  effective: number | null;
  /** `override` when this tenant has its own value, `default` when it runs on the server's. */
  source: Source;
}

export function rowsOf(limits: TenantLimits): LimitRow[] {
  return LIMITS.map((spec) => ({
    spec,
    effective: limits.effective[spec.key],
    source: limits.overrides[spec.key] === null ? "default" : "override"
  }));
}

export const hasOverrides = (limits: TenantLimits): boolean =>
  LIMITS.some(({ key }) => limits.overrides[key] !== null);

/** The text of each field, as it is typed. Empty is "use the default". */
export type Draft = Record<LimitKey, string>;

export function draftOf(overrides: LimitValues): Draft {
  const text = (v: number | null) => (v === null ? "" : String(v));
  return {
    max_concurrent_queries: text(overrides.max_concurrent_queries),
    query_timeout_secs: text(overrides.query_timeout_secs),
    max_result_rows: text(overrides.max_result_rows)
  };
}

export type FieldResult = { ok: true; value: number | null } | { ok: false; error: string };

/** The largest value one field accepts: its bound, or the server's ceiling when lower. */
export function maxFor(spec: LimitSpec, ceiling: number | null): number {
  return ceiling !== null && ceiling > 0 ? Math.min(spec.bound, ceiling) : spec.bound;
}

/**
 * One field's text as a value. Empty is no override. Digits only (commas and spaces are
 * ignored, so `10,000` pastes), at least 1, and no more than the bound or the ceiling.
 */
export function parseField(spec: LimitSpec, text: string, ceiling: number | null): FieldResult {
  const t = text.replace(/[\s,]/g, "");
  if (t === "") return { ok: true, value: null };
  if (!/^\d+$/.test(t)) return { ok: false, error: "Whole numbers only." };
  const value = Number(t);
  if (value < 1) return { ok: false, error: "At least 1. Leave it empty to use the default." };
  const max = maxFor(spec, ceiling);
  if (value > max) {
    const why = max < spec.bound ? " on this Airhouse" : "";
    return { ok: false, error: `At most ${number.format(max)}${why}.` };
  }
  return { ok: true, value };
}

export interface ParsedDraft {
  /** The values to send, or `null` while any field is wrong. */
  values: LimitValues | null;
  errors: Partial<Record<LimitKey, string>>;
}

export function parseDraft(draft: Draft, ceiling: LimitValues): ParsedDraft {
  const values: LimitValues = { ...CLEARED };
  const errors: Partial<Record<LimitKey, string>> = {};
  for (const spec of LIMITS) {
    const r = parseField(spec, draft[spec.key], ceiling[spec.key]);
    if (r.ok) values[spec.key] = r.value;
    else errors[spec.key] = r.error;
  }
  return { values: Object.keys(errors).length === 0 ? values : null, errors };
}

/** Whether the draft differs from what is stored. A field that does not parse differs. */
export function isDirty(draft: Draft, overrides: LimitValues, ceiling: LimitValues): boolean {
  return LIMITS.some((spec) => {
    const r = parseField(spec, draft[spec.key], ceiling[spec.key]);
    return !r.ok || r.value !== overrides[spec.key];
  });
}

/** What the failed read or write was, from the server's status. */
export type LimitsFailure =
  "no-route" | "not-configured" | "no-tenant" | "removing" | "unreachable" | "invalid" | "other";

export function failureOf(status: number | undefined): LimitsFailure {
  switch (status) {
    case 501:
      return "no-route";
    case 503:
      return "not-configured";
    case 404:
      return "no-tenant";
    case 409:
      return "removing";
    case 502:
      return "unreachable";
    case 400:
      return "invalid";
    default:
      return "other";
  }
}
