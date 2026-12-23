/**
 * Which manifest capability each `ctx.<area>.<op>` needs: the CLI's copy of
 * the fail-closed gates in the server's Oxy Functions host.
 *
 * The gate fields and the host ops behind them come from
 * `host-contract.gen.ts`, which a Rust test renders from the host's own
 * values and keeps current (`just gen-host-contract` regenerates it). This file
 * adds what the host cannot say: the manifest key, the fix to print, and how a
 * manifest entry declares the capability. A gate the host has and this file
 * lacks, or an entry here for a gate the host does not have, is a compile
 * error. `oxyc validate` and `oxyc publish` use it to answer, before the
 * upload, what the host would answer at the first call.
 */

import { GATE_OPS } from "./host-contract.gen.js";

/** A `FunctionCapabilities` gate field, as the host names it. */
export type GateField = keyof typeof GATE_OPS;

const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);

/** `spec.<a>.<b> === true`. */
function flag(spec: Record<string, unknown>, a: string, b: string): boolean {
  const block = spec[a];
  return isObject(block) && block[b] === true;
}

/** `spec.oxygen.<a>.<b> === value`: a platform action the function asks for. */
/** `oxygen.sourceUploads.pipelines` names at least one valid pipeline. */
function uploadsNamePipelines(spec: Record<string, unknown>): boolean {
  const oxygen = spec.oxygen;
  if (!isObject(oxygen) || !isObject(oxygen.sourceUploads)) return false;
  const listed = oxygen.sourceUploads.pipelines;
  return (
    Array.isArray(listed) &&
    listed.some((n) => typeof n === "string" && /^[A-Za-z0-9_.-]{1,128}$/.test(n))
  );
}

function oxygenAsks(spec: Record<string, unknown>, a: string, b: string, value: string): boolean {
  const oxygen = spec.oxygen;
  if (!isObject(oxygen)) return false;
  const block = oxygen[a];
  return isObject(block) && block[b] === value;
}

export interface GatedCapability {
  /** The `FunctionCapabilities` field in host.rs that gates these ops. */
  readonly hostField: GateField;
  /** The capability as the docs and the host's refusals name it: `storage.write`. */
  readonly manifest: string;
  /** What to add to the function's oxy-app.json entry — the fix. */
  readonly declare: string;
  /**
   * The `ctx` members that need this gate, as paths under `ctx`:
   * `storage.put`, `oltp.*` (every op of that area), `tx` (`ctx.tx(...)` itself).
   */
  readonly ops: readonly string[];
  /**
   * `manifest`: the gate is a flag on the function's entry, and `declares`
   * answers from the manifest alone.
   *
   * `destination`: the gate depends on WHICH database the call names and what
   * kind of store it is — a customer warehouse needs the reason, Airhouse does
   * not, the org's OLTP is refused outright — and only the server knows the
   * kind. `function-engines.ts` answers at publish; offline, `function-lint.ts`
   * checks the `destinations` allowlist and says the rest was skipped.
   */
  readonly gate: "manifest" | "destination";
  /** True when the function's manifest entry declares the capability. */
  declares(spec: Record<string, unknown>, database?: string): boolean;
}

/**
 * Every gate in `FunctionCapabilities`, keyed by its host field. The type
 * requires exactly the fields in `GATE_OPS`, so a missing or extra key is a
 * compile error.
 *
 * `storage_retention`, `fetch_max_bytes`, `events_writer`, `event_catalog` and
 * `source_upload_pipelines` are also fields of that struct and are deliberately
 * absent here: a retention policy, a byte ceiling, the writer a publish is
 * written as, the build's declared events (the app-level `events` block, which
 * the manifest schema checks `events.publish` against) and the pipelines an
 * upload may name (its gate is `source_uploads`) shape a call that is allowed
 * rather than gate a capability. `catalog_install` is absent too: it marks a
 * catalog install's run, not a gate a manifest opens. `device_org_read` is
 * absent as well: it narrows `org_read` for a frontline device's run, and no
 * manifest key names it.
 */
const ENTRIES = {
  secrets_write: {
    manifest: "secrets.write",
    declare: '"secrets": { "write": true }',
    ops: GATE_OPS.secrets_write,
    gate: "manifest",
    declares: (spec) => flag(spec, "secrets", "write")
  },
  email_send: {
    manifest: "email.send",
    declare: '"email": { "send": true }',
    ops: GATE_OPS.email_send,
    gate: "manifest",
    declares: (spec) => flag(spec, "email", "send")
  },
  notify_kinds: {
    manifest: "notify",
    declare: '"notify": { "kinds": { "<kind>": {} } }',
    ops: GATE_OPS.notify_kinds,
    gate: "manifest",
    declares: (spec) => isObject(spec.notify)
  },
  org_read: {
    manifest: "org.read",
    declare: '"org": { "read": true }',
    ops: GATE_OPS.org_read,
    gate: "manifest",
    declares: (spec) => flag(spec, "org", "read")
  },
  platform_facts: {
    manifest: "platform.facts",
    declare: '"platform": { "facts": true }',
    ops: GATE_OPS.platform_facts,
    gate: "manifest",
    declares: (spec) => flag(spec, "platform", "facts")
  },
  decisions: {
    manifest: "decisions.enabled",
    declare: '"decisions": { "enabled": true }',
    ops: GATE_OPS.decisions,
    gate: "manifest",
    declares: (spec) => flag(spec, "decisions", "enabled")
  },
  storage_read: {
    manifest: "storage.read",
    declare: '"storage": { "read": true }',
    ops: GATE_OPS.storage_read,
    gate: "manifest",
    declares: (spec) => flag(spec, "storage", "read")
  },
  storage_write: {
    manifest: "storage.write",
    declare: '"storage": { "write": true }',
    ops: GATE_OPS.storage_write,
    gate: "manifest",
    declares: (spec) => flag(spec, "storage", "write")
  },
  oltp: {
    manifest: "oltp.enabled",
    declare: '"oltp": { "enabled": true }',
    // `oltp.*` is a ctx area wildcard, not a host op name.
    ops: ["oltp.*"],
    gate: "manifest",
    declares: (spec) => flag(spec, "oltp", "enabled")
  },
  airhouse: {
    manifest: "airhouse.enabled",
    declare: '"airhouse": { "enabled": true }',
    // `airhouse.*` is a ctx area wildcard; the lint also lists `events.changes` by hand.
    ops: ["airhouse.*", "events.changes"],
    gate: "manifest",
    declares: (spec) => flag(spec, "airhouse", "enabled")
  },
  events: {
    manifest: "events",
    declare: '"events": { "publish": ["<name>"] }',
    ops: GATE_OPS.events,
    gate: "manifest",
    // As the host's `publishes()`: only a non-empty `events.publish` grants it.
    declares: (spec) =>
      isObject(spec.events) && Array.isArray(spec.events.publish) && spec.events.publish.length > 0
  },
  calls: {
    manifest: "calls",
    declare: '"calls": { "<app>": ["<function>"] }',
    ops: GATE_OPS.calls,
    gate: "manifest",
    // As the host: the app's top-level `calls` (merged into each function's
    // spec by the lint, because it grants every function) names at least one pair.
    declares: (spec) =>
      isObject(spec.calls) &&
      Object.values(spec.calls).some((fns) => Array.isArray(fns) && fns.length > 0)
  },
  customer_warehouse_writes: {
    manifest: "customerWarehouseWrites",
    declare: '"customerWarehouseWrites": { "<database>": "<why this write stays there>" }',
    // ctx member paths: `tx` is `ctx.tx(...)` itself, not the host op `tx.begin`.
    ops: ["warehouse.insert", "warehouse.exec", "warehouse.upsert", "tx"],
    gate: "destination",
    declares: (spec, database) => {
      const writes = spec.customerWarehouseWrites;
      if (database === undefined || !isObject(writes)) return false;
      const reason = writes[database];
      return typeof reason === "string" && reason.trim() !== "";
    }
  },
  frontline_devices: {
    manifest: "oxygen.frontline.devices",
    declare: '"oxygen": { "frontline": { "devices": "manage" } }',
    ops: GATE_OPS.frontline_devices,
    gate: "manifest",
    // Asks, never grants: an org admin approves it after publish. The lint
    // checks the ask, which is all a bundle can say.
    declares: (spec) => oxygenAsks(spec, "frontline", "devices", "manage")
  },
  source_uploads: {
    manifest: "oxygen.sourceUploads",
    declare: '"oxygen": { "sourceUploads": { "pipelines": ["<pipeline name>"] } }',
    ops: GATE_OPS.source_uploads,
    gate: "manifest",
    declares: (spec) => uploadsNamePipelines(spec)
  },
  llm: {
    manifest: "llm.enabled",
    declare: '"llm": { "enabled": true }',
    ops: GATE_OPS.llm,
    gate: "manifest",
    declares: (spec) => flag(spec, "llm", "enabled")
  }
} as const satisfies Record<GateField, Omit<GatedCapability, "hostField">>;

/** The entries as a list, in the order above, with `hostField` taken from the key. */
export const GATED_CAPABILITIES: readonly GatedCapability[] = (
  Object.keys(ENTRIES) as GateField[]
).map((hostField) => ({ hostField, ...ENTRIES[hostField] }));

/** What `{ files }` on an app call needs besides `calls`: they are read from this app's storage. */
export const STORAGE_READ = ENTRIES.storage_read;

/**
 * The `ctx.warehouse` / `ctx.tx` writes, which also need the database in the
 * function's `destinations` — `write_destinations` on the host, checked by
 * `check_write_destination` before any capability: "an empty allowlist denies
 * every database". Not a `FunctionCapabilities` field, so not in the map above.
 */
export const WRITE_OPS: readonly string[] = GATED_CAPABILITIES.filter(
  (c) => c.gate === "destination"
).flatMap((c) => c.ops);

/** The gates a `ctx` member path needs — usually one; `storage.copy` needs two. */
export function capabilitiesFor(member: string): GatedCapability[] {
  const area = member.split(".")[0] ?? member;
  return GATED_CAPABILITIES.filter((c) => c.ops.includes(member) || c.ops.includes(`${area}.*`));
}
