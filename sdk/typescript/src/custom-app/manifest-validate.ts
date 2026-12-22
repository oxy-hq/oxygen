// `validateOxyAppManifest` — one validator for `oxy-app.json`, run by the SDK's
// loader, `oxyc validate`, `oxyc publish` and the Vite plugin.
//
// THREE LAYERS, ONE ANSWER. The JSON Schema (`manifest-schema.ts`, generated from
// the type) says what each field is; a few rules the schema cannot say — the
// v1 shapes, "at least one invocation surface" — are checked here; and the
// notification catalogue's own checks (`notification-catalog.ts`) run last, on
// the same manifest. Every finding carries a `path` a tool can point at and a
// `message` that names the field and the fix.
//
// ERRORS AND WARNINGS. A wrong type, a bad name, a missing required field is an
// error: the platform would refuse or misread it. A field the schema does not
// know is a WARNING — the server ignores what it does not read, and refusing a
// field a newer SDK added would break every app on a slightly older `oxyc` —
// but it is said, because a typo'd `timeoutSecond` is the commonest mistake a
// manifest holds, and silently ignored is how it used to be found: in
// production, at the first timeout (except under `STRICT_UNKNOWN`, below).
//
// A SMALL WALKER, NOT A SCHEMA ENGINE. It covers exactly the keywords the
// generator emits — `manifest-schema.test.ts` pins that list — so this module
// carries no dependency and runs in a browser, a Vite config and `oxyc` alike.
// Nothing past ES2020.

import { checkFunctionSchemas } from "./function-schema";
import { accessRule } from "./manifest-access-rule";
import { concurrencyRule } from "./manifest-concurrency-rule";
import { mailRule } from "./manifest-mail-rule";
import { readPlaneRule } from "./manifest-read-plane-rule";
import {
  CALLS_MAX_PAIRS,
  FUNCTION_NAME_RULE,
  isValidFunctionName,
  isValidSlug,
  SCREEN_PATH_PATTERN,
  SCREEN_PATH_RULE,
  SLUG_RULE
} from "./manifest-rules";
import { type ManifestSchemaNode, OXY_APP_SCHEMA } from "./manifest-schema";
import { checkNotifications } from "./notification-catalog";
import { checkWidgets } from "./widgets";

/** One finding about a manifest. */
export interface ManifestIssue {
  /** `error`: the platform refuses or misreads this. `warning`: it publishes, but is probably a mistake. */
  level: "error" | "warning";
  /** Dotted path from the root (`functions.sync.timeoutSeconds`), or `(root)`. */
  path: string;
  /** A sentence naming the field and what to change. */
  message: string;
}

/** The v1 fields a v2 manifest must not carry. */
const V1_FIELDS = ["products", "writers"] as const;

/** The message for a v1 manifest — the loader, the plugin and `oxyc` all say this. */
export const V1_MANIFEST_MESSAGE =
  "oxy-app.json is schemaVersion 2 (identity-only); the v1 fields `products` and `writers` are no longer supported";

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);

/**
 * Closed sets the SERVER reads leniently: a value outside the set is logged
 * and dropped there, not refused, so refusing it here would be stricter than
 * the platform. Each is a warning that says what the server does instead.
 */
const LENIENT_ENUMS: ReadonlyArray<{ path: RegExp; because: string }> = [
  {
    // `RetentionPolicy::from_rules` (custom_apps_storage/retention.rs) warns
    // and skips the whole rule: a broader sibling rule then applies to the
    // prefix, else nothing does and the bytes are kept.
    path: /^storage\.retention\.\d+\.expireAfter$/,
    because:
      "the platform drops this rule with a warning, so a broader sibling rule applies to the prefix, else it never expires"
  }
];

/** A path inside a function's `inputSchema` / `outputSchema`. */
const IN_FUNCTION_SCHEMA = /^functions\.[^.]+\.(inputSchema|outputSchema)(\.|$)/;

/** The schema's answer about `raw`, as `ManifestIssue`s. Never throws. */
export function validateOxyAppManifest(raw: unknown): ManifestIssue[] {
  if (!isRecord(raw)) {
    return [{ level: "error", path: "(root)", message: "the top level must be an object" }];
  }
  const issues: ManifestIssue[] = [];

  // The two checks with their own sentences, ahead of the schema's: a v1
  // manifest gets told it is one, not that `schemaVersion` must equal 2.
  if (raw.schemaVersion !== 2) {
    issues.push({
      level: "error",
      path: "schemaVersion",
      message:
        `schemaVersion must be 2 (got ${JSON.stringify(raw.schemaVersion)}); ` +
        "v1 manifests are no longer supported — upgrade to the identity-only shape"
    });
  }
  const v1 = V1_FIELDS.some((field) => raw[field] !== undefined);
  if (v1) issues.push({ level: "error", path: "(root)", message: V1_MANIFEST_MESSAGE });

  const violations: Violation[] = [];
  walk(OXY_APP_SCHEMA, raw, [], violations);
  for (const violation of violations) {
    const path = violation.path.join(".");
    if (path === "schemaVersion") continue;
    if (v1 && violation.kind === "unknown" && (V1_FIELDS as readonly string[]).includes(path)) {
      continue;
    }
    const lenient = violation.kind === "enum" && LENIENT_ENUMS.find((l) => l.path.test(path));
    if (lenient) {
      issues.push({
        level: "warning",
        path,
        message: `${describe(violation)} — ${lenient.because}`
      });
      continue;
    }
    issues.push({
      level: levelOf(violation, path),
      path,
      message: messageOf(violation, path)
    });
  }

  issues.push(
    ...surfaceRule(raw),
    ...accessRule(raw),
    ...mailRule(raw),
    ...eventsRule(raw),
    ...callsRule(raw),
    ...oltpChangesRule(raw),
    ...readPlaneRule(raw),
    ...concurrencyRule(raw)
  );

  // The catalogue's checks know more about `notifications` than the schema does
  // (which categories exist, which kinds a function sends), so where both speak
  // about one path the catalogue's sentence is the one kept.
  // `checkWidgets` does the same for `widgets`.
  const catalogue = [
    ...checkNotifications(raw),
    ...checkWidgets(raw),
    ...checkFunctionSchemas(raw)
  ];
  const said = new Set(catalogue.map((f) => f.path));
  // A function's `inputSchema` / `outputSchema` is the subset check's alone,
  // whole subtree: the walker calls an unknown keyword there a warning, where
  // the server refuses it.
  const kept = issues.filter(
    (issue) => !said.has(issue.path) && !IN_FUNCTION_SCHEMA.test(issue.path)
  );
  for (const f of catalogue) kept.push({ level: f.level, path: f.path, message: f.message });

  return dedupe(kept);
}

/** `true` when `raw` is a v1 manifest: the shape a migration guide answers. */
export function isV1Manifest(raw: unknown): boolean {
  return (
    isRecord(raw) &&
    (raw.schemaVersion !== 2 || V1_FIELDS.some((field) => raw[field] !== undefined))
  );
}

/** One error per path, the first said; warnings are kept as they come. */
function dedupe(issues: ManifestIssue[]): ManifestIssue[] {
  const seen = new Set<string>();
  const out: ManifestIssue[] = [];
  for (const issue of issues) {
    if (issue.level === "error") {
      if (seen.has(issue.path)) continue;
      seen.add(issue.path);
    }
    out.push(issue);
  }
  return out;
}

/**
 * At least one of `route` / `schedule` / `airwayStep` / `webhook` / `mail` / `on` / `callable` / `task` must be active
 * — `route` defaults to true only when no other surface is declared. A function
 * nothing can invoke is a bundle entry the author forgot to wire.
 */
function surfaceRule(raw: Record<string, unknown>): ManifestIssue[] {
  if (!isRecord(raw.functions)) return [];
  const out: ManifestIssue[] = [];
  for (const [name, fn] of Object.entries(raw.functions)) {
    if (!isRecord(fn)) continue;
    const other =
      fn.schedule !== undefined ||
      fn.airwayStep !== undefined ||
      fn.webhook !== undefined ||
      fn.mail !== undefined ||
      fn.on !== undefined ||
      fn.callable === true ||
      fn.task === true;
    const route = typeof fn.route === "boolean" ? fn.route : !other;
    if (!route && !other) {
      out.push({
        level: "error",
        path: `functions.${name}`,
        message: `function ${JSON.stringify(name)} must enable at least one of route/schedule/airwayStep/webhook/mail`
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

/** An event name: the Rust side's rule (hyphens are not allowed). */
const EVENT_NAME = /^[a-z][a-z0-9]*(\.[a-z0-9]+)*$/;
/** An `on` table entry: `[<database>:]<schema>.<table>`. */
const ON_TABLE = /^([A-Za-z0-9_-]+:)?[A-Za-z_][A-Za-z0-9_]*\.[A-Za-z_][A-Za-z0-9_]*$/;
/** An `on` entry: `<app-slug>/<event-name>`. */
const ON_REF = /^[a-z0-9-]+\/[a-z][a-z0-9]*(\.[a-z0-9]+)*$/;

/**
 * Event wiring the schema cannot say: catalogue names are well formed, every
 * `events.publish` entry is declared in the app's `events`, and every `on`
 * entry is qualified (`<app-slug>/<event-name>`). Shape errors (a non-array
 * `publish`) are the schema's; this skips what is not the right type.
 */
function eventsRule(raw: Record<string, unknown>): ManifestIssue[] {
  const out: ManifestIssue[] = [];
  const declared = isRecord(raw.events) ? raw.events : {};
  for (const name of Object.keys(declared)) {
    if (!EVENT_NAME.test(name)) {
      out.push({
        level: "error",
        path: `events.${name}`,
        message: `event name ${JSON.stringify(name)} must match ${EVENT_NAME.source} — lowercase, dot-separated, starting with a letter (no hyphens)`
      });
    }
  }
  if (!isRecord(raw.functions)) return out;
  for (const [name, fn] of Object.entries(raw.functions)) {
    if (!isRecord(fn)) continue;
    const publish =
      isRecord(fn.events) && Array.isArray(fn.events.publish) ? fn.events.publish : [];
    publish.forEach((event, i) => {
      if (typeof event !== "string" || Object.keys(declared).includes(event)) return;
      out.push({
        level: "error",
        path: `functions.${name}.events.publish.${i}`,
        message: `function ${JSON.stringify(name)} publishes ${JSON.stringify(event)}, which is not declared in the top-level \`events\`; declare it there with a \`schema\``
      });
    });
    const on = Array.isArray(fn.on) ? fn.on : fn.on === undefined ? [] : [fn.on];
    on.forEach((entry, i) => {
      out.push(...onEntryIssues(name, fn.on, entry, i));
    });
  }
  return out;
}

/**
 * What is wrong with entry `i` of function `name`'s `on`, if anything: a table
 * that is not `[<database>:]<schema>.<table>`, or an event that is not
 * `<app-slug>/<event-name>`. `on` is the field as written, one entry or a
 * list, which decides the path the issue names.
 */
function onEntryIssues(name: string, on: unknown, entry: unknown, i: number): ManifestIssue[] {
  if (isRecord(entry)) {
    const spec = entry.table;
    if (typeof spec !== "string" || ON_TABLE.test(spec)) return [];
    const at = Array.isArray(on) ? `on.${i}.table` : "on.table";
    return [
      {
        level: "error",
        path: `functions.${name}.${at}`,
        message: `function ${JSON.stringify(name)} watches table ${JSON.stringify(spec)}; write <database>:<schema>.<table> (the database may be left out for the app's own app_<writer> schema)`
      }
    ];
  }
  if (typeof entry !== "string" || ON_REF.test(entry)) return [];
  const at = typeof on === "string" ? "on" : `on.${i}`;
  return [
    {
      level: "error",
      path: `functions.${name}.${at}`,
      message: `function ${JSON.stringify(name)} \`${at}\` ${JSON.stringify(entry)} must be <app-slug>/<event-name> and match ${ON_REF.source}`
    }
  ];
}

/**
 * `calls`: app-slug keys, each a non-empty list of unique function names, at
 * most `CALLS_MAX_PAIRS` pairs in total. Shape errors (a non-object `calls`,
 * a non-array value) are the schema's; this skips what is not the right type.
 */
function callsRule(raw: Record<string, unknown>): ManifestIssue[] {
  const out: ManifestIssue[] = [];
  if (!isRecord(raw.calls)) return out;
  let pairs = 0;
  for (const [app, fns] of Object.entries(raw.calls)) {
    if (!isValidSlug(app)) {
      out.push({
        level: "error",
        path: `calls.${app}`,
        message: `calls key ${JSON.stringify(app)} must be an app slug: ${SLUG_RULE}`
      });
    }
    if (!Array.isArray(fns)) continue;
    if (fns.length === 0) {
      out.push({
        level: "error",
        path: `calls.${app}`,
        message: `calls.${app} must list at least one function name`
      });
    }
    const seen = new Set<string>();
    fns.forEach((fn, i) => {
      if (typeof fn !== "string") return;
      pairs += 1;
      if (!isValidFunctionName(fn)) {
        out.push({
          level: "error",
          path: `calls.${app}.${i}`,
          message: `function name ${JSON.stringify(fn)} in calls.${app} must be ${FUNCTION_NAME_RULE}`
        });
      }
      if (seen.has(fn)) {
        out.push({
          level: "error",
          path: `calls.${app}.${i}`,
          message: `calls.${app} lists ${JSON.stringify(fn)} more than once`
        });
      }
      seen.add(fn);
    });
  }
  if (pairs > CALLS_MAX_PAIRS) {
    out.push({
      level: "error",
      path: "calls",
      message: `calls names ${pairs} (app, function) pairs; the most allowed is ${CALLS_MAX_PAIRS}`
    });
  }
  return out;
}

/**
 * Blocks the SERVER reads strictly, refusing a key it does not know where the
 * rest of the manifest ignores one: there an unknown field is an error, saying
 * why, instead of the usual warning.
 */
const STRICT_UNKNOWN: ReadonlyArray<{ path: RegExp; because: string }> = [
  {
    // The server's publish-time reader of this block refuses unknown keys.
    path: /^oltpChanges\./,
    because:
      "the platform refuses a key it does not know in `oltpChanges`, where a misspelt `exclude` would capture the columns it meant to leave out"
  },
  {
    // Publish refuses a key a concurrency block does not have: it is a limit
    // the author believes holds.
    path: /^functions\.[^.]+\.concurrency\./,
    because:
      "the platform refuses a key it does not know in a function's `concurrency`; the settings are `group` and `max`"
  }
];

/** The strict block `path` is an unknown key in, if any. */
const strictUnknown = (violation: Violation, path: string) =>
  violation.kind === "unknown" ? STRICT_UNKNOWN.find((s) => s.path.test(path)) : undefined;

/** A schema violation's level: an unknown key warns, except in a strict block. */
function levelOf(violation: Violation, path: string): ManifestIssue["level"] {
  if (violation.kind !== "unknown") return "error";
  return strictUnknown(violation, path) ? "error" : "warning";
}

/** A schema violation's sentence, with a strict block's reason added. */
function messageOf(violation: Violation, path: string): string {
  const strict = strictUnknown(violation, path);
  return strict ? `unknown field ${label(violation.path)}: ${strict.because}` : describe(violation);
}

/**
 * Longest table or column name `oltpChanges` accepts: the server's OLTP
 * `MAX_NAME_LEN` (63-byte identifiers, less the longest `app_` … `_rw` wrapping).
 */
const OLTP_NAME_MAX = 63 - "app_".length - "_rw".length;
/** The server's OLTP `validate_name`, without the length (`OLTP_NAME_MAX`). */
const OLTP_NAME = /^[a-z][a-z0-9_]*$/;
/** The same rule as a sentence: the server's `capturable_name_rule`, word for word. */
const OLTP_NAME_RULE = `1-${OLTP_NAME_MAX} characters, a lowercase letter then lowercase letters, digits or underscores`;

const isCapturableName = (name: string): boolean =>
  name.length <= OLTP_NAME_MAX && OLTP_NAME.test(name);

/**
 * `oltpChanges`: the refusals of the server's publish-time reader of this
 * block, in its words — at least one table,
 * table and column names the OLTP rule accepts, no column twice in one
 * `exclude`, and a `migrations` block beside it. Shape errors are the
 * schema's; this skips what is not the right type.
 */
function oltpChangesRule(raw: Record<string, unknown>): ManifestIssue[] {
  const block = raw.oltpChanges;
  if (!isRecord(block)) return [];
  const out: ManifestIssue[] = [];
  if (raw.migrations === undefined || raw.migrations === null) {
    out.push({
      level: "error",
      path: "oltpChanges",
      message:
        "`oltpChanges` needs a `migrations` block: a captured table must be created by the app's own migrations"
    });
  }
  const tables = block.tables;
  if (!isRecord(tables)) return out;
  if (Object.keys(tables).length === 0) {
    out.push({
      level: "error",
      path: "oltpChanges.tables",
      message:
        "`oltpChanges.tables` is empty: name at least one table to capture, or remove the `oltpChanges` block"
    });
  }
  for (const [table, spec] of Object.entries(tables)) {
    if (!isCapturableName(table)) {
      out.push({
        level: "error",
        path: `oltpChanges.tables.${table}`,
        message: `\`oltpChanges.tables\` names ${JSON.stringify(table)}, which is not a table name the platform accepts: use ${OLTP_NAME_RULE}`
      });
    }
    if (!isRecord(spec) || !Array.isArray(spec.exclude)) continue;
    const seen = new Set<string>();
    spec.exclude.forEach((column, i) => {
      if (typeof column !== "string") return;
      const at = `oltpChanges.tables.${table}.exclude`;
      if (!isCapturableName(column)) {
        out.push({
          level: "error",
          path: `${at}.${i}`,
          message: `\`${at}\` names ${JSON.stringify(column)}, which is not a column name the platform accepts: use ${OLTP_NAME_RULE}`
        });
      } else if (seen.has(column)) {
        out.push({
          level: "error",
          path: `${at}.${i}`,
          message: `\`${at}\` lists ${JSON.stringify(column)} more than once`
        });
      }
      seen.add(column);
    });
  }
  return out;
}

// ── The walker ──────────────────────────────────────────────────────────────

type ViolationKind =
  | "type"
  | "required"
  | "unknown"
  | "enum"
  | "const"
  | "pattern"
  | "minLength"
  | "maxLength"
  | "range"
  | "maxItems"
  | "uniqueItems"
  | "propertyName"
  | "anyOf";

interface Violation {
  kind: ViolationKind;
  path: string[];
  /** The schema node the value failed, for the sentence. */
  node: ManifestSchemaNode;
  /** The value, where the sentence quotes it. */
  value: unknown;
}

function resolve(node: ManifestSchemaNode): ManifestSchemaNode {
  if (node.$ref === undefined) return node;
  const name = node.$ref.replace(/^#\/definitions\//, "");
  const target = OXY_APP_SCHEMA.definitions[name];
  if (target === undefined) throw new Error(`oxy-app.schema.json: unresolved $ref ${node.$ref}`);
  // A `$ref` beside a `description` (how the generator annotates a property):
  // the description is the property's, the shape is the target's.
  return target;
}

function matchesType(type: string, value: unknown): boolean {
  switch (type) {
    case "object":
      return isRecord(value);
    case "array":
      return Array.isArray(value);
    case "string":
      return typeof value === "string";
    case "boolean":
      return typeof value === "boolean";
    case "number":
      return typeof value === "number" && Number.isFinite(value);
    case "integer":
      return typeof value === "number" && Number.isInteger(value);
    case "null":
      return value === null;
    default:
      return true;
  }
}

function walk(raw: ManifestSchemaNode, value: unknown, path: string[], out: Violation[]): void {
  const node = resolve(raw);
  const fail = (kind: ViolationKind, at: string[] = path): void => {
    out.push({ kind, path: at, node, value });
  };

  if (node.type !== undefined) {
    const types = Array.isArray(node.type) ? node.type : [node.type];
    if (!types.some((t) => matchesType(t, value))) {
      fail("type");
      return;
    }
  }
  if (node.enum !== undefined && !node.enum.some((allowed) => allowed === value)) {
    fail("enum");
    return;
  }
  if (node.const !== undefined && node.const !== value) {
    fail("const");
    return;
  }
  if (node.anyOf !== undefined) {
    const fits = node.anyOf.some((branch) => {
      const scratch: Violation[] = [];
      walk(branch, value, path, scratch);
      return scratch.length === 0;
    });
    if (!fits) {
      fail("anyOf");
      return;
    }
  }

  if (typeof value === "string") {
    if (node.pattern !== undefined && !new RegExp(node.pattern).test(value)) fail("pattern");
    else if (node.minLength !== undefined && value.length < node.minLength) fail("minLength");
    else if (node.maxLength !== undefined && value.length > node.maxLength) fail("maxLength");
    return;
  }
  if (typeof value === "number") {
    if (
      (node.minimum !== undefined && value < node.minimum) ||
      (node.maximum !== undefined && value > node.maximum)
    ) {
      fail("range");
    }
    return;
  }
  if (Array.isArray(value)) {
    walkList(node, value, path, out);
    return;
  }
  if (!isRecord(value)) return;

  const properties = node.properties ?? {};
  for (const name of node.required ?? []) {
    if (value[name] === undefined) fail("required", [...path, name]);
  }
  for (const [name, member] of Object.entries(value)) {
    if (member === undefined) continue;
    const at = [...path, name];
    const declared = properties[name];
    if (declared !== undefined) {
      walk(declared, member, at, out);
      continue;
    }
    const pattern = node.propertyNames?.pattern;
    if (pattern !== undefined && !new RegExp(pattern).test(name)) {
      fail("propertyName", at);
      continue;
    }
    const extra = node.additionalProperties;
    if (extra === false) fail("unknown", at);
    else if (isRecord(extra)) walk(extra as ManifestSchemaNode, member, at, out);
  }
}

/**
 * A list against its (resolved) node: `maxItems` on the list itself, then each
 * entry against `items`, then `uniqueItems`.
 */
function walkList(
  node: ManifestSchemaNode,
  list: unknown[],
  path: string[],
  out: Violation[]
): void {
  if (node.maxItems !== undefined && list.length > node.maxItems) {
    out.push({ kind: "maxItems", path, node, value: list });
  }
  if (node.items !== undefined) {
    list.forEach((item, i) => {
      walk(node.items as ManifestSchemaNode, item, [...path, String(i)], out);
    });
  }
  if (node.uniqueItems === true) repeats(node, list, path, out);
}

/**
 * `uniqueItems`: one violation per entry that repeats an earlier one, at the
 * repeat. Entries are compared as their JSON, which is exact for the strings
 * the schema lists.
 */
function repeats(
  node: ManifestSchemaNode,
  items: unknown[],
  path: string[],
  out: Violation[]
): void {
  const seen = new Set<string>();
  items.forEach((item, i) => {
    const key = String(JSON.stringify(item));
    if (seen.has(key)) {
      out.push({ kind: "uniqueItems", path: [...path, String(i)], node, value: item });
    }
    seen.add(key);
  });
}

// ── Sentences ───────────────────────────────────────────────────────────────

/** `function "sync" \`timeoutSeconds\``, or `\`build.outDir\``, or `the top level`. */
function label(path: string[]): string {
  if (path.length === 0) return "the top level";
  if (path[0] === "functions" && path.length >= 2) {
    const fn = JSON.stringify(path[1]);
    const rest = path.slice(2).join(".");
    return rest === "" ? `function ${fn}` : `function ${fn} \`${rest}\``;
  }
  return `\`${path.join(".")}\``;
}

const ARTICLES: Record<string, string> = {
  object: "an object",
  array: "an array",
  string: "a string",
  boolean: "a boolean",
  number: "a number",
  integer: "an integer",
  null: "null"
};

function typePhrase(node: ManifestSchemaNode): string {
  const types = (Array.isArray(node.type) ? node.type : [node.type ?? ""]).filter((t) => t !== "");
  const named = types.map((t) => ARTICLES[t] ?? t);
  if (named.length === 0) return "a value the schema allows";
  const main = named.filter((n) => n !== "null");
  const base = (main.length > 0 ? main : named).join(" or ");
  return main.length < named.length ? `${base} or null` : base;
}

function isNumeric(node: ManifestSchemaNode): boolean {
  return node.type === "integer" || node.type === "number";
}

/** `an integer in [1, 300]`, `a positive integer`, `an integer of at least 1`. */
function numberPhrase(node: ManifestSchemaNode): string {
  const noun = node.type === "integer" ? "integer" : "number";
  const { minimum, maximum } = node;
  if (minimum !== undefined && maximum !== undefined)
    return `an ${noun} in [${minimum}, ${maximum}]`;
  if (minimum === 1 && noun === "integer") return "a positive integer";
  if (minimum !== undefined) return `${ARTICLES[noun]} of at least ${minimum}`;
  if (maximum !== undefined) return `${ARTICLES[noun]} of at most ${maximum}`;
  return ARTICLES[noun] ?? noun;
}

function oneOf(values: unknown[]): string {
  const quoted = values.map((v) => JSON.stringify(v));
  if (quoted.length <= 1) return quoted.join("");
  return `${quoted.slice(0, -1).join(", ")} or ${quoted[quoted.length - 1]}`;
}

/**
 * A string that fails its pattern. A screen path says its whole rule, as a
 * slug does: the regex alone does not tell an author that "/stores" is
 * written "stores".
 */
function patternSentence(who: string, v: Violation): string {
  const pattern = v.node.pattern;
  if (pattern === SCREEN_PATH_PATTERN.source) {
    return `${who} ${JSON.stringify(v.value)} must be ${SCREEN_PATH_RULE}`;
  }
  return pattern === "\\S"
    ? `${who} must be a non-empty string`
    : `${who} must match ${pattern ?? ""}`;
}

/** A list with too many entries, or an entry that repeats an earlier one. */
function listSentence(who: string, kind: "maxItems" | "uniqueItems", v: Violation): string {
  if (kind === "uniqueItems") {
    return `${who} repeats ${JSON.stringify(v.value)}: list each entry once`;
  }
  return (
    `${who} must list at most ${v.node.maxItems} entries` +
    (Array.isArray(v.value) ? ` (it lists ${v.value.length})` : "")
  );
}

function describe(v: Violation): string {
  const at = v.path.join(".");
  const who = label(v.path);

  if (at === "slug") {
    if (typeof v.value !== "string" || v.value.trim() === "") {
      return "`slug` is required and must be a non-empty string";
    }
    return (
      `\`slug\` ${JSON.stringify(v.value)} is invalid — use ${SLUG_RULE}; it becomes the app's ` +
      "served path and OLTP schema name, so a malformed slug is refused at publish"
    );
  }
  if (at === "functions" && v.kind === "type") {
    return "functions must be an object keyed by function name";
  }

  switch (v.kind) {
    case "propertyName":
      return (
        `function name ${JSON.stringify(v.path[v.path.length - 1])} must match ` +
        `${v.node.propertyNames?.pattern ?? ""} — ${FUNCTION_NAME_RULE}; a malformed name cannot become functions/<name>.js`
      );
    case "required":
      return `${who} is required`;
    case "unknown":
      return `unknown field ${who}: the platform ignores what it does not read, so check the spelling against the schema`;
    case "type":
      // A numeric field says its range on a wrong type too: "an integer in
      // [1, 300]" is the whole rule, where "a number" is half of it.
      return `${who} must be ${isNumeric(v.node) ? numberPhrase(v.node) : typePhrase(v.node)}`;
    case "range":
      return `${who} must be ${numberPhrase(v.node)}`;
    case "enum":
      return `${who} must be ${oneOf(v.node.enum ?? [])}`;
    case "const":
      return `${who} must be ${JSON.stringify(v.node.const)}`;
    case "pattern":
      return patternSentence(who, v);
    case "minLength":
      return v.node.minLength === 1
        ? `${who} must be a non-empty string`
        : `${who} must be at least ${v.node.minLength} characters`;
    case "maxLength":
      return `${who} must be at most ${v.node.maxLength} characters`;
    case "maxItems":
    case "uniqueItems":
      return listSentence(who, v.kind, v);
    case "anyOf":
      return `${who} does not match any shape the schema allows`;
    default: {
      const unreachable: never = v.kind;
      return unreachable;
    }
  }
}
