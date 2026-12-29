// "At least one invocation surface" for each function, and `devices` only
// beside a route: the two function rules about how a function is reached.
//
// No imports beyond the issue type: shared by the loader, `oxyc` and the Vite
// plugin.

import type { ManifestIssue } from "./manifest-validate";

type Rec = Record<string, unknown>;
const isRec = (v: unknown): v is Rec => typeof v === "object" && v !== null && !Array.isArray(v);

/** Surfaces other than `route`, each active when it says so. */
const OTHER_SURFACES: ReadonlyArray<(fn: Rec) => boolean> = [
  (fn) => fn.schedule !== undefined,
  (fn) => fn.airwayStep !== undefined,
  (fn) => fn.webhook !== undefined,
  (fn) => fn.mail !== undefined,
  (fn) => fn.on !== undefined,
  (fn) => fn.callable === true,
  (fn) => fn.task === true,
  (fn) => fn.pipelineSource === true
];

/**
 * Whether the function is served over HTTP: `route` as written, else true only
 * when no other surface is declared. A `pipelineSource` function never is,
 * whatever `route` says (`FunctionManifestEntry::served_over_http`); its other
 * triggers, `route: true` included, are `checkPipelines`' to refuse.
 */
function routeOf(fn: Rec, other: boolean): boolean {
  if (fn.pipelineSource === true) return false;
  return typeof fn.route === "boolean" ? fn.route : !other;
}

/**
 * At least one of `route` / `schedule` / `airwayStep` / `webhook` / `mail` /
 * `on` / `callable` / `task` / `pipelineSource` must be active. A function
 * nothing can invoke is a bundle entry the author forgot to wire.
 */
export function surfaceRule(raw: Rec): ManifestIssue[] {
  if (!isRec(raw.functions)) return [];
  const out: ManifestIssue[] = [];
  for (const [name, fn] of Object.entries(raw.functions)) {
    if (!isRec(fn)) continue;
    const other = OTHER_SURFACES.some((active) => active(fn));
    const route = routeOf(fn, other);
    if (!route && !other) {
      out.push({
        level: "error",
        path: `functions.${name}`,
        message: `function ${JSON.stringify(name)} must enable at least one of route/schedule/airwayStep/webhook/mail/pipelineSource`
      });
    }
    // A device reaches a function through its route alone, so `devices`
    // without one would publish an opt-in nothing can use.
    if (fn.devices === true && !route) {
      out.push({
        level: "error",
        path: `functions.${name}.devices`,
        message: `function ${JSON.stringify(name)} declares \`devices: true\` but its route is off: a device calls a function through its route`
      });
    }
  }
  return out;
}
