/** One thing a write changed: what it was and what it became, as short text. */
export interface AuditChangeLine {
  /** The field that changed; empty when the recorded value is not an object. */
  key: string;
  before: string;
  after: string;
}

const NOTHING = "none";

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);

/** A value as an auditor reads it: a string bare, anything else as compact JSON. */
const show = (value: unknown): string => {
  if (value === null || value === undefined) return NOTHING;
  if (typeof value === "string") return value;
  return JSON.stringify(value);
};

const same = (a: unknown, b: unknown): boolean => JSON.stringify(a) === JSON.stringify(b);

/**
 * What an audit row's `before` and `after` say changed, one line per field that differs.
 * A grant has no `before` and a removal no `after`: the missing side reads "none". Fields
 * that are equal on both sides are left out, so a re-scope shows the scope and not the role.
 */
export const auditChange = (before: unknown, after: unknown): AuditChangeLine[] => {
  const was = before ?? null;
  const now = after ?? null;
  if (was === null && now === null) return [];
  const a = isRecord(was) ? was : null;
  const b = isRecord(now) ? now : null;
  if ((was !== null && !a) || (now !== null && !b)) {
    return same(was, now) ? [] : [{ key: "", before: show(was), after: show(now) }];
  }
  const keys = [...new Set([...Object.keys(a ?? {}), ...Object.keys(b ?? {})])].sort();
  return keys
    .filter((key) => !same(a?.[key], b?.[key]))
    .map((key) => ({ key, before: show(a?.[key]), after: show(b?.[key]) }));
};
