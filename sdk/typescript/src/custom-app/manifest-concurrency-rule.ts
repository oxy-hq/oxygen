// `concurrency` on a function: the one refusal of the platform's publish
// check the schema cannot say, in its words, so `oxyc validate` says what
// publish would.
//
// The schema says each block's shape (a `group` name, a `max` from 1 to 16,
// no other key). This says the rule across functions: every function that
// names a group gives it the same `max`. A group has one limit; with two,
// which one held would depend on which run was queued first.
//
// No imports beyond the issue type: shared by the loader, `oxyc` and the Vite
// plugin. The block's type lives here too, and `manifest-types.ts` re-exports
// it: the schema generator follows the import.

import type { ManifestIssue } from "./manifest-validate";

/** `functions.<name>.concurrency`: the group the function's queued runs share. */
export interface OxyAppConcurrencyManifest {
  /**
   * The group's name, shared by the functions that name it: 1 to 64 lower-case
   * letters, digits, `-` and `_`, starting with a letter or a digit.
   * @pattern ^[a-z0-9][a-z0-9_-]{0,63}$
   */
  group: string;
  /**
   * How many of the group's queued runs may run at once.
   * @asType integer
   * @minimum 1
   * @maximum 16
   */
  max: number;
}

type Rec = Record<string, unknown>;
const isRec = (v: unknown): v is Rec => typeof v === "object" && v !== null && !Array.isArray(v);

/** Functions naming one group with different `max`, for every function of a raw manifest. Never throws. */
export function concurrencyRule(raw: Rec): ManifestIssue[] {
  if (!isRec(raw.functions)) return [];
  const first = new Map<string, { name: string; max: number }>();
  const out: ManifestIssue[] = [];
  for (const [name, spec] of Object.entries(raw.functions)) {
    const block = isRec(spec) ? spec.concurrency : undefined;
    if (!isRec(block) || typeof block.group !== "string" || typeof block.max !== "number") {
      continue;
    }
    const { group, max } = block;
    const seen = first.get(group);
    if (!seen) {
      first.set(group, { name, max });
      continue;
    }
    if (seen.max === max) continue;
    out.push({
      level: "error",
      path: `functions.${name}.concurrency.max`,
      message: `Functions ${JSON.stringify(seen.name)} and ${JSON.stringify(name)} both name concurrency group ${JSON.stringify(group)}, with max ${seen.max} and ${max}. A group has one max: give functions.${seen.name}.concurrency.max and functions.${name}.concurrency.max the same number.`
    });
  }
  return out;
}
