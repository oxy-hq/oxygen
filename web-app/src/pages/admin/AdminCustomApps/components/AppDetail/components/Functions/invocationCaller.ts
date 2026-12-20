import type { InvocationCaller } from "@/types/appPauses";

/** How a caller reads on an invocation row: the kind as a short prefix, the label after it. */
export interface CallerText {
  /** `user`, `token` or `system`: the prefix. */
  kind: InvocationCaller["kind"];
  /** The person's email or the credential's name; "system" has none. */
  label: string | null;
  /** The whole thing in one string, for a tooltip and a test. */
  text: string;
}

/**
 * Who made an invocation, for a row. `undefined` is a server that predates the field (no
 * column at all); `null` is a row that records nothing, which reads "—" rather than
 * borrowing "system": a person's call with no record is not the scheduler's.
 */
export function callerText(
  caller: InvocationCaller | null | undefined
): CallerText | "none" | null {
  if (caller === undefined) return null;
  if (caller === null) return "none";
  const label = caller.kind === "system" ? null : caller.label?.trim() || null;
  return { kind: caller.kind, label, text: label ? `${caller.kind} · ${label}` : caller.kind };
}
