// What the manifest grants one function — `FunctionCapabilities` in `host.rs`,
// read off the app's `oxy-app.json` the way the host and `oxyc`'s
// `declares(spec)` read it (`sdk/cli/src/publish/capabilities.ts`).
//
// THE MANIFEST IS THE WHOLE `oxy-app.json` PLUS A FUNCTION NAME
// the app's `slug` derives the OLTP and Airhouse schema (hyphens become
// underscores), and `destinations` / `customerWarehouseWrites` are
// per function. Making a caller split them invites the two halves to disagree.

import { HOST_LIMITS } from "./host-contract.gen";
import { contextError } from "./host-error";

/** The loose shape a JSON import of `oxy-app.json` satisfies. */
export interface ManifestLike {
  slug?: string;
  functions?: Record<string, Record<string, unknown> | undefined>;
  /** The notification catalogue; `createTestContext` refuses one publish would. */
  notifications?: unknown;
  /** The apps this app's functions may call: app slug -> function names. */
  calls?: Record<string, unknown>;
}

/** `FunctionCapabilities` for one function, plus its write allowlist. */
export interface FunctionGates {
  functionName: string;
  slug: string;
  /** `app_<slug>` with `-` → `_`, or `null` when the slug cannot back a writer. */
  writerSchema: string | null;
  secretsWrite: boolean;
  emailSend: boolean;
  /**
   * `notify.kinds`: each kind `ctx.notify` may send, mapped to whether it is
   * critical; `null` when the function does not declare `notify` at all.
   */
  notifyKinds: Record<string, boolean> | null;
  orgRead: boolean;
  /** `platform.facts` — the manifest half; the deployment's internal orgs are the host's. */
  platformFacts: boolean;
  /** `llm.enabled` — `ctx.llm.complete`. */
  llm: boolean;
  /** `decisions.enabled` — `ctx.math`. */
  decisions: boolean;
  /** `oxygen.frontline.devices: "manage"` — the manifest half; an org admin's approval is the host's. */
  frontlineDevices: boolean;
  /** `oxygen.sourceUploads.pipelines` lists at least one — the manifest half, as above. */
  sourceUploads: boolean;
  /** The valid pipeline names `oxygen.sourceUploads.pipelines` lists, sorted. */
  sourceUploadPipelines: string[];
  storageRead: boolean;
  storageWrite: boolean;
  oltp: boolean;
  airhouse: boolean;
  /**
   * `events.publish`: the bare event names the function may publish; `null`
   * when it declares none, which is what the host refuses `ctx.events` for.
   */
  events: Set<string> | null;
  /**
   * `calls`: the `"<app>/<function>"` pairs the manifest declares, for every
   * function of the app; `null` when it declares none, which is what the host
   * refuses `ctx.apps` for.
   */
  calls: Set<string> | null;
  /** `destinations`: the databases `ctx.warehouse` writes and `ctx.tx` may name. */
  destinations: string[];
  /** `customerWarehouseWrites`: database → the non-blank reason, blank ones dropped. */
  customerWarehouseWrites: Record<string, string>;
  /** `fetch.maxResponseBytes`, when the entry raises the ceiling. */
  fetchMaxBytes: number | null;
}

const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);

/** `spec.<a>.<b> === true` — `flag` in `capabilities.ts`. */
function flag(spec: Record<string, unknown>, a: string, b: string): boolean {
  const block = spec[a];
  return isObject(block) && block[b] === true;
}

/**
 * The server's schema-name limit: 63 (Postgres' identifier cap) less `app_`
 * and the longest role suffix `_rw`. Generated: read from `HOST_LIMITS` in
 * `host-contract.gen.ts`, which `just gen-host-contract` rewrites.
 */
export const MAX_SCHEMA_NAME_LEN = HOST_LIMITS.maxSchemaNameLen;

/**
 * `app_writer_name` + `WriterRef::schema_name`: the schema an app's slug
 * derives, or `null` when it derives none.
 *
 * Both halves matter. `app_writer_name` refuses a slug containing `_` outright
 * — `my_app` would otherwise alias the hyphenated sibling `my-app` onto one
 * schema and role — and then runs the derived name through `validate_name`,
 * which is what rejects a leading digit, an over-long name, and any character
 * outside `[a-z0-9_]`. Skipping that second half handed back a schema for slugs
 * the host answers `None` for, which is the difference between a green test and
 * a closed `ctx.oltp` in production.
 */
export function writerSchema(slug: string): string | null {
  if (slug.includes("_")) return null;
  const name = slug.replace(/-/g, "_");
  if (name === "" || name.length > MAX_SCHEMA_NAME_LEN) return null;
  if (!/^[a-z]/.test(name)) return null;
  if (!/^[a-z0-9_]+$/.test(name)) return null;
  return `app_${name}`;
}

/** `notify_kinds` in `host.rs`: `null` without the block, kind → critical with it. */
function notifyKinds(spec: Record<string, unknown>): Record<string, boolean> | null {
  if (!isObject(spec.notify)) return null;
  const kinds = isObject(spec.notify.kinds) ? spec.notify.kinds : {};
  const out: Record<string, boolean> = {};
  for (const [kind, k] of Object.entries(kinds)) {
    out[kind] = isObject(k) && k.critical === true;
  }
  return out;
}

/** `spec.oxygen.<a>.<b> === value` — a platform action the function asks for. */
function asks(spec: Record<string, unknown>, a: string, b: string, value: string): boolean {
  const oxygen = spec.oxygen;
  if (!isObject(oxygen)) return false;
  const block = oxygen[a];
  return isObject(block) && block[b] === value;
}
/** A pipeline name an ask may carry: `valid_pipeline_name` in `platform_access.rs`. */
export const PIPELINE_NAME = /^[A-Za-z0-9_.-]{1,128}$/;

/** `PlatformActionSpecs::pipelines`: the valid names, once each, sorted. */
function uploadPipelines(spec: Record<string, unknown>): string[] {
  const oxygen = spec.oxygen;
  if (!isObject(oxygen) || !isObject(oxygen.sourceUploads)) return [];
  const listed = oxygen.sourceUploads.pipelines;
  if (!Array.isArray(listed)) return [];
  const names = listed.filter((n): n is string => typeof n === "string" && PIPELINE_NAME.test(n));
  return [...new Set(names)].sort();
}
/** `events` in `host.rs`: `null` without a declared type, the declared names with one. */
function events(spec: Record<string, unknown>): Set<string> | null {
  if (!isObject(spec.events) || !Array.isArray(spec.events.publish)) return null;
  const names = spec.events.publish.filter((n): n is string => typeof n === "string");
  return names.length > 0 ? new Set(names) : null;
}

/** `calls` in `host.rs`: `null` unless the top-level `calls` names at least one pair. */
function calls(manifest: ManifestLike): Set<string> | null {
  if (!isObject(manifest.calls)) return null;
  const pairs = new Set<string>();
  for (const [app, fns] of Object.entries(manifest.calls)) {
    if (!Array.isArray(fns)) continue;
    for (const fn of fns) if (typeof fn === "string") pairs.add(`${app}/${fn}`);
  }
  return pairs.size > 0 ? pairs : null;
}

/** Read the gates for `functionName` from `manifest`, or throw naming what is missing. */
export function readGates(manifest: ManifestLike, functionName: string): FunctionGates {
  const spec = manifest.functions?.[functionName];
  if (!isObject(spec)) {
    const known = Object.keys(manifest.functions ?? {});
    throw contextError(
      `oxy-app.json declares no function "${functionName}" (functions: ${known.length ? known.join(", ") : "none"})`
    );
  }
  const slug = typeof manifest.slug === "string" ? manifest.slug : "";
  const destinations = Array.isArray(spec.destinations)
    ? spec.destinations.filter((d): d is string => typeof d === "string")
    : [];
  const customerWarehouseWrites: Record<string, string> = {};
  if (isObject(spec.customerWarehouseWrites)) {
    for (const [db, reason] of Object.entries(spec.customerWarehouseWrites)) {
      if (typeof reason === "string" && reason.trim() !== "") customerWarehouseWrites[db] = reason;
    }
  }
  const fetch = isObject(spec.fetch) ? spec.fetch : {};
  return {
    functionName,
    slug,
    writerSchema: writerSchema(slug),
    secretsWrite: flag(spec, "secrets", "write"),
    emailSend: flag(spec, "email", "send"),
    notifyKinds: notifyKinds(spec),
    orgRead: flag(spec, "org", "read"),
    platformFacts: flag(spec, "platform", "facts"),
    llm: flag(spec, "llm", "enabled"),
    decisions: flag(spec, "decisions", "enabled"),
    frontlineDevices: asks(spec, "frontline", "devices", "manage"),
    sourceUploads: uploadPipelines(spec).length > 0,
    sourceUploadPipelines: uploadPipelines(spec),
    storageRead: flag(spec, "storage", "read"),
    storageWrite: flag(spec, "storage", "write"),
    oltp: flag(spec, "oltp", "enabled"),
    airhouse: flag(spec, "airhouse", "enabled"),
    events: events(spec),
    calls: calls(manifest),
    destinations,
    customerWarehouseWrites,
    fetchMaxBytes: typeof fetch.maxResponseBytes === "number" ? fetch.maxResponseBytes : null
  };
}
