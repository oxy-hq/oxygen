// `readOnly` / `reactive` on a function: the refusals of the platform's publish
// check, in its words and in its order, so `oxyc validate` says what publish would.
//
// The schema says the types; this says what the schema cannot: `reactive`
// needs `readOnly` and a route, `maxAgeSeconds` is 1..3600, and a read-only
// function may not also write, send or cache by itself.
//
// No imports beyond the issue type: shared by the loader, `oxyc` and the Vite
// plugin.

import type { ManifestIssue } from "./manifest-validate";

/** `maxAgeSeconds` when `reactive` names none. */
export const REACTIVE_DEFAULT_MAX_AGE_SECS = 60;
/** The largest `maxAgeSeconds`. */
export const REACTIVE_MAX_AGE_SECS = 3600;

type Rec = Record<string, unknown>;
const isRec = (v: unknown): v is Rec => typeof v === "object" && v !== null && !Array.isArray(v);
const present = (v: unknown): boolean => v !== undefined && v !== null;
const nonEmptyArray = (v: unknown): boolean => Array.isArray(v) && v.length > 0;
const at = (v: unknown, key: string): unknown => (isRec(v) ? v[key] : undefined);

/** What `readOnly: true` refuses beside it: the manifest path and whether the spec grants it. */
export const READ_ONLY_EXCLUDES: ReadonlyArray<readonly [string, (spec: Rec) => boolean]> = [
  ["destinations", (s) => nonEmptyArray(s.destinations)],
  [
    "customerWarehouseWrites",
    (s) => isRec(s.customerWarehouseWrites) && Object.keys(s.customerWarehouseWrites).length > 0
  ],
  ["secrets.write", (s) => at(s.secrets, "write") === true],
  ["email.send", (s) => at(s.email, "send") === true],
  ["notify", (s) => present(s.notify)],
  ["events.publish", (s) => nonEmptyArray(at(s.events, "publish"))],
  ["storage.write", (s) => at(s.storage, "write") === true],
  ["webhook", (s) => present(s.webhook)],
  ["mail", (s) => present(s.mail)],
  ["cache", (s) => present(s.cache)],
  // Every `ctx.llm.complete` spends the org's key, so a read-only function
  // (whose result may be reused) may not hold it.
  ["llm", (s) => at(s.llm, "enabled") === true]
];

/** The sentence for a `reactive` block that is not `{ maxAgeSeconds?: 1..3600 }`, or undefined. */
function reactiveProblem(reactive: unknown): string | undefined {
  if (!isRec(reactive)) return "must be an object.";
  const stray = Object.keys(reactive).find((k) => k !== "maxAgeSeconds");
  if (stray !== undefined) {
    return `${JSON.stringify(stray)} is not a reactive setting; the only one is maxAgeSeconds.`;
  }
  const secs = reactive.maxAgeSeconds;
  if (!present(secs)) return undefined;
  const ok =
    typeof secs === "number" &&
    Number.isInteger(secs) &&
    secs >= 1 &&
    secs <= REACTIVE_MAX_AGE_SECS;
  return ok
    ? undefined
    : `maxAgeSeconds must be a whole number of seconds from 1 to ${REACTIVE_MAX_AGE_SECS}, not ${JSON.stringify(secs)}.`;
}

/** The first read-plane problem of function `name`, if any (the server reports one per function). */
function functionIssue(name: string, spec: Rec): ManifestIssue | undefined {
  const where = `functions.${name}`;
  const error = (path: string, message: string): ManifestIssue => ({
    level: "error",
    path,
    message
  });
  if (present(spec.readOnly) && typeof spec.readOnly !== "boolean") {
    return error(
      `${where}.readOnly`,
      `${where}.readOnly must be true or false. Set it to true, or delete it.`
    );
  }
  const readOnly = spec.readOnly === true;
  if (present(spec.reactive)) {
    const problem = reactiveProblem(spec.reactive);
    if (problem) {
      return error(
        `${where}.reactive`,
        `${where}.reactive: ${problem} Write it as { "maxAgeSeconds": <1 to ${REACTIVE_MAX_AGE_SECS}> }, or {} for ${REACTIVE_DEFAULT_MAX_AGE_SECS} seconds.`
      );
    }
    if (!readOnly) {
      return error(
        `${where}.reactive`,
        `function ${JSON.stringify(name)} declares reactive without readOnly: true. Only a function that only reads can have its result reused. Add "readOnly": true to ${where}, or delete its reactive block.`
      );
    }
    if (spec.route === false) {
      return error(
        `${where}.reactive`,
        `function ${JSON.stringify(name)} declares reactive with route: false. A reactive result is reused for the page that calls it, so the function needs a route. Delete ${where}.route, or delete its reactive block.`
      );
    }
  }
  if (!readOnly) return undefined;
  const clash = READ_ONLY_EXCLUDES.find(([, granted]) => granted(spec));
  if (!clash) return undefined;
  return error(
    `${where}.readOnly`,
    `function ${JSON.stringify(name)} declares readOnly: true and ${clash[0]}. A read-only function may not write, send or cache by itself. Move the ${clash[0]} work to another function, or delete ${where}.readOnly.`
  );
}

/** `readOnly` / `reactive` issues for every function of a raw manifest. Never throws. */
export function readPlaneRule(raw: Rec): ManifestIssue[] {
  if (!isRec(raw.functions)) return [];
  const out: ManifestIssue[] = [];
  for (const [name, spec] of Object.entries(raw.functions)) {
    if (!isRec(spec)) continue;
    const issue = functionIssue(name, spec);
    if (issue) out.push(issue);
  }
  return out;
}
