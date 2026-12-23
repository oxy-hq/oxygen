/**
 * The host's words, gates, op names and rules, as `@oxy-hq/sdk/testing`
 * enforces them on an app's unit tests.
 *
 * TWO KINDS OF EXPORT.
 *
 * GENERATED from the server's own values: `HOST_OPS`, the ops of each gate
 * (`GATES`), the limits (`FETCH_MAX_BYTES`, `MAX_OPEN_TRANSACTIONS`,
 * `RESERVED_NOTIFY_KIND_PREFIX`, `MAX_NOTIFY_THREAD_CHARS`) and the dialect
 * names and `ON CONFLICT` facts (`DIALECTS`). They are read from
 * `host-contract.gen.ts`. Never edit that file: `just gen-host-contract`
 * rewrites it, and a Rust unit test fails when it is stale. What stays here
 * is only what the server cannot state: each gate's manifest name and which
 * dialect opens transactions.
 *
 * HELD TO THE HOST BY A RUST TEXT SCAN: `REFUSALS`, `ABSENT_GLOBALS` and
 * `FETCH_RULES`. (`SURFACES` is written by hand and nothing checks it.) Every
 * string in `REFUSALS` is quoted
 * from the host's source, never paraphrased. `{placeholder}`s stand for what
 * the host formats in (`{database}`, `{dialect}`, ...) and use the host's own
 * names. `sdk_testing_drift.rs`, beside `host.rs`, `include_str!`s this file
 * and fails when a `refusal:` here is no longer a sentence its `source:` file
 * contains, when `ABSENT_GLOBALS` differs from `oxyc`'s lint list, or when
 * `FETCH_RULES` differs from `is_safe_outbound`. One direction only: this
 * file is checked against the host, the host is never checked against this
 * file.
 *
 * THAT SCAN READS TEXT, NOT TYPESCRIPT. After stripping comments it takes
 * every object whose key line ends `: {` and carries `source:` and
 * `refusal:` lines, the `name:` / `member:` lines of `ABSENT_GLOBALS`, and
 * every quoted string in `FETCH_RULES`. Keep those keys spelled as they are,
 * each `refusal:` a single string literal, and none of them behind a comment
 * that is not a full-line one.
 *
 * NO `contractVersion` (§7, answer 10): a reworded refusal reaches an app on
 * its next SDK bump, which is the right moment to see it; a version field
 * with no consumer is a mechanism nobody reads.
 */

import { DIALECT_FACTS, GATE_OPS, HOST_LIMITS, HOST_OPS } from "./host-contract.gen";

/**
 * Every name the host pages an op under, in the registry's order. Generated:
 * re-exported from `host-contract.gen.ts`. The `HostOp` type is this list, so
 * `"warehouse.inserts"` does not compile.
 */
export { HOST_OPS };

/** One of the host's closed list of op names. */
export type HostOp = (typeof HOST_OPS)[number];

/**
 * The surface `reply_json` prefixes a refusal with (`runtime.rs`): a thrown
 * `HostError`'s message is `"<surface>: <host message>"`. Every `tx.*` verb —
 * `begin_oltp` included — answers under `ctx.tx`, because one op carries all
 * six.
 */
export const SURFACES = {
  query: "ctx.query",
  queryStream: "ctx.queryStream",
  fetch: "ctx.fetch",
  warehouse: "ctx.warehouse",
  tx: "ctx.tx",
  oltp: "ctx.oltp",
  airhouse: "ctx.airhouse",
  secretsSet: "ctx.secrets.set",
  emailSend: "ctx.email.send",
  notify: "ctx.notify",
  storage: "ctx.storage",
  orgPeople: "ctx.org.people",
  orgPlaces: "ctx.org.places",
  orgAssignments: "ctx.org.assignments",
  platformFacts: "ctx.platform.facts",
  llm: "ctx.llm.complete",
  tasks: "ctx.tasks.enqueue",
  tasksHold: "ctx.tasks.hold",
  math: "ctx.math",
  oxygen: "ctx.oxygen",
  semanticQuery: "ctx.semantic.query",
  airwayRun: "ctx.airway.run",
  events: "ctx.events",
  apps: "ctx.apps"
} as const;

/** One refusal the host writes: the file it is quoted from and its template. */
export interface RefusalTemplate {
  readonly source: string;
  readonly refusal: string;
}

/**
 * Every refusal the context throws, quoted from the host. The context renders
 * a template by substituting its `{placeholder}`s and prefixing the surface.
 */
export const REFUSALS = {
  secretsWrite: {
    source: "host/capability_refusals.rs",
    // The host method embeds its own surface, and `reply_json` prefixes it
    // again, so a function sees `ctx.secrets.set: ctx.secrets.set: this …`.
    // Reproduced, not corrected: the context throws what production throws.
    refusal:
      "ctx.secrets.set: this function has not declared the `secrets.write` capability (add it to oxy-app.json to permit writes)"
  },
  emailSend: {
    source: "host/capability_refusals.rs",
    refusal:
      'EmailCapabilityMissing: this function has not declared the `email.send` capability (add "email": { "send": true } to its oxy-app.json entry)'
  },
  notifyCapability: {
    source: "host/notify_op.rs",
    refusal:
      'NotifyCapabilityMissing: this function has not declared the `notify` capability (add "notify": { "kinds": { "<kind>": {} } } to its oxy-app.json entry)'
  },
  eventsCapability: {
    source: "host/capability_refusals.rs",
    refusal:
      'EventsCapabilityMissing: this function has not declared the `events` capability (add "events": { "publish": ["<name>"] } to its oxy-app.json entry)'
  },
  appsCapability: {
    source: "host/apps_op.rs",
    refusal:
      'AppsCapabilityMissing: this function has not declared the apps it calls (add "calls": { "<app>": ["<function>"] } to oxy-app.json)'
  },
  appCallUndeclared: {
    source: "host/apps_op.rs",
    refusal:
      'AppCallRefused: oxy-app.json does not declare a call to {app}/{function} (add it under "calls")'
  },
  appCallNames: {
    source: "host/apps_op.rs",
    refusal: "AppCallRefused: `app` and `function` must be non-empty strings"
  },
  appCallFiles: {
    source: "host/apps_files.rs",
    refusal: "AppCallRefused: `files` must be a list of storage keys"
  },
  appCallTooManyFiles: {
    source: "host/apps_files.rs",
    refusal: "AppCallRefused: {count} files; at most {max} files go with one call"
  },
  eventKeyInvalid: {
    source: "host/events_op.rs",
    refusal: "EventKeyInvalid: `key` must be 1–200 characters"
  },
  eventKeyNul: {
    source: "host/events_op.rs",
    refusal: "EventKeyInvalid: `key` must not contain U+0000"
  },
  notifyKindUndeclared: {
    source: "host/notify_op.rs",
    refusal:
      'NotifyKindUndeclared: kind `{kind}` is not declared for this function (add "notify": { "kinds": { "{kind}": {} } } to its oxy-app.json entry) — a kind is what a person mutes, so each one is named up front'
  },
  // Checked while the payload is parsed, after the capability and before the
  // declared-kinds check; `{prefix}` is `RESERVED_KIND_PREFIX` (`oxy.`).
  notifyKindReserved: {
    source: "notifications/input.rs",
    refusal:
      "NotifyKindReserved: kind `{kind}` starts with `{prefix}`, which is reserved for Oxygen's own notices; rename it"
  },
  // `bad()` in the same parser: every other payload refusal is this label and
  // a reason, rendered into `{why}` from the two templates after it.
  notifyInvalidPayload: {
    source: "notifications/input.rs",
    refusal: "InvalidNotifyPayload: {why}"
  },
  notifyFieldType: {
    source: "notifications/input.rs",
    refusal: "`{name}` must be a string"
  },
  notifyThreadLength: {
    source: "notifications/input.rs",
    refusal: "`thread` must be 1–128 characters"
  },
  orgPeople: {
    source: "host.rs",
    refusal:
      'OrgCapabilityMissing: this function has not declared the `org.read` capability (add "org": { "read": true } to its oxy-app.json entry)'
  },
  orgMember: {
    source: "host.rs",
    refusal:
      'OrgCapabilityMissing: this function has not declared the `org.read` capability (add "org": { "read": true } to its oxy-app.json entry) — ctx.org.{member}'
  },
  platformFacts: {
    source: "host/platform_facts/serve.rs",
    refusal:
      'PlatformCapabilityMissing: this function has not declared the `platform.facts` capability (add "platform": { "facts": true } to its oxy-app.json entry)'
  },
  llm: {
    source: "host/llm_op.rs",
    refusal:
      'LlmCapabilityMissing: this function has not declared the `llm` capability (add "llm": { "enabled": true } to its oxy-app.json entry).'
  },
  // `ctx.tasks.enqueue`: `bad()` and `refused()` prefix a reason, rendered
  // into `{why}` from the templates after each.
  taskBadRequest: {
    source: "host/tasks_op.rs",
    refusal: "TaskBadRequest: {why}"
  },
  taskMemberType: {
    source: "host/tasks_op.rs",
    refusal: "`{key}` must be a string"
  },
  taskFunctionMissing: {
    source: "host/tasks_op.rs",
    refusal: "the first argument must name one of this app's functions"
  },
  taskKeyRequired: {
    source: "host/tasks_op.rs",
    refusal: "`key` is required: a live task with the same key absorbs the enqueue"
  },
  taskKeyLength: {
    source: "host/tasks_op.rs",
    refusal: "`key` is {chars} characters; the limit is {MAX_TASK_KEY_CHARS}"
  },
  taskRefLength: {
    source: "host/tasks_op.rs",
    refusal:
      "`ref` is {chars} characters; the limit is {MAX_TASK_REF_CHARS}. A task carries an id, not data: keep the data in the app's own store"
  },
  taskDelay: {
    source: "host/tasks_op.rs",
    refusal: "`delaySeconds` must be a whole number from 0 to {MAX_TASK_DELAY_SECS}"
  },
  taskRefused: {
    source: "host/tasks_op.rs",
    refusal: "TaskRefused: {why}"
  },
  taskNoFunction: {
    source: "host/tasks_op.rs",
    refusal: "this app has no function `{name}` in the build the {environment} environment serves"
  },
  taskNotMarked: {
    source: "host/tasks_op.rs",
    refusal:
      'function `{name}` is not marked `"task": true` in the build the {environment} environment serves (add it to its oxy-app.json entry)'
  },
  // `ctx.tasks.hold`: its two options, refused through `taskBadRequest`.
  holdReasonType: {
    source: "host/tasks_hold_op.rs",
    refusal: "`reason` must be a string"
  },
  holdReasonLength: {
    source: "host/tasks_hold_op.rs",
    refusal:
      "`reason` is {chars} characters; the limit is {MAX_HOLD_REASON_CHARS}. A hold carries a label, not data"
  },
  holdForSeconds: {
    source: "host/tasks_hold_op.rs",
    refusal:
      "`forSeconds` must be a whole number from {MIN_HOLD_SECS} to {MAX_HOLD_SECS} (a minute to a week); leave it out to hold until released"
  },
  holdArguments: {
    source: "host/tasks_hold_op.rs",
    refusal: "ctx.tasks.hold takes { reason?, forSeconds? }"
  },
  taskEnqueueLimit: {
    source: "host/tasks_op.rs",
    refusal:
      "TaskEnqueueLimit: this invocation exceeded the {MAX_TASK_ENQUEUES_PER_INVOCATION}-enqueue limit of ctx.tasks.enqueue"
  },
  taskQueueFull: {
    source: "host/tasks_op.rs",
    refusal:
      "TaskQueueFull: this app already has {MAX_LIVE_TASKS} live tasks in the {environment} environment, the limit; let some finish, or reuse a key"
  },
  decisions: {
    source: "host/math_op.rs",
    refusal:
      'DecisionsCapabilityMissing: this function has not declared the `decisions` capability (add "decisions": { "enabled": true } to its oxy-app.json entry)'
  },
  // `ctx.math.run` of a run that is not this app's, or no run at all.
  decisionRunNotFound: {
    source: "host/math_op.rs",
    refusal: "DecisionNotFound: decision run `{run_id}` not found"
  },
  frontlineDevices: {
    source: "host/app_access_op.rs",
    refusal:
      'OxygenCapabilityMissing: this function has not declared the `oxygen.frontline.devices` capability (add "oxygen": { "frontline": { "devices": "manage" } } to its oxy-app.json entry). An org admin must also approve it.'
  },
  sourceUploads: {
    source: "host/app_access_op.rs",
    refusal:
      'OxygenCapabilityMissing: this function has not declared the `oxygen.sourceUploads` capability (add "oxygen": { "sourceUploads": { "pipelines": ["<pipeline name>"] } } to its oxy-app.json entry). An org admin must also approve it.'
  },
  storageWrite: {
    source: "host.rs",
    refusal:
      'StorageCapabilityMissing: this function has not declared the `storage.write` capability (add "storage": { "write": true } to its oxy-app.json entry)'
  },
  storageRead: {
    source: "host.rs",
    refusal:
      'StorageCapabilityMissing: this function has not declared the `storage.read` capability (add "storage": { "read": true } to its oxy-app.json entry)'
  },
  oltp: {
    source: "host.rs",
    refusal:
      'OltpCapabilityMissing: this function has not declared the `oltp` capability (add "oltp": { "enabled": true } to its oxy-app.json entry). The schema it writes is derived from the app\'s own slug — the manifest only enables access.'
  },
  airhouse: {
    source: "host/airhouse_ops.rs",
    refusal:
      'AirhouseCapabilityMissing: this function has not declared the `airhouse` capability (add "airhouse": { "enabled": true } to its oxy-app.json entry). The schema it writes is derived from the app\'s own slug — the manifest only enables access.'
  },
  destinationNotDeclared: {
    source: "host.rs",
    refusal:
      "database '{database}' is not in this function's `destinations` allowlist (declare it in oxy-app.json to permit writes)"
  },
  databaseNotConfigured: {
    source: "host.rs",
    refusal: "database '{database}' is not configured for this project"
  },
  managedOltpWrite: {
    source: "core-runtime/destinations.rs",
    refusal:
      "database '{database}' is the org's OLTP store, which this surface reaches as the read-only analyst — write this app's own records with ctx.oltp"
  },
  customerWarehouseWrite: {
    source: "core-runtime/destinations.rs",
    refusal:
      'database \'{database}\' is a customer warehouse, and customer warehouses are read-only to apps. Facts this app records belong in Airhouse (ctx.airhouse); records it edits belong in ctx.oltp. If this write has to stay, say why on the function in oxy-app.json: "customerWarehouseWrites": { "{database}": "<reason>" }'
  },
  customerWarehouseTransaction: {
    source: "core-runtime/destinations.rs",
    refusal:
      ". A ctx.tx transaction counts as a write even when it only reads — read with ctx.warehouse.query instead"
  },
  upsertUnsupported: {
    source: "upsert_support.rs",
    refusal:
      "warehouse.upsert is not supported on {dialect}: it compiles to `INSERT … ON CONFLICT … DO UPDATE`, which only Postgres and DuckDB parse. Use warehouse.insert, or warehouse.exec with this warehouse's own upsert statement."
  },
  transactionOpen: {
    source: "host/tx_ops.rs",
    refusal: "could not open a transaction on '{database}': {e}"
  },
  transactionUnsupported: {
    source: "transaction.rs",
    refusal:
      "{backend} does not support multi-statement transactions — ctx.tx() requires a Postgres-backed database (`type: postgres`). Use ctx.warehouse.{insert,exec,upsert} for single-statement writes."
  },
  transactionsOpen: {
    source: "tx.rs",
    refusal:
      "this invocation already has {MAX_OPEN} transactions open. Commit or roll one back before opening another."
  },
  transactionFinished: {
    source: "runtime.rs",
    refusal:
      "{label}: this transaction is already finished — {what} was called after the callback returned"
  },
  transactionFnNotFunction: {
    source: "runtime.rs",
    refusal: "{signature}: fn must be a function"
  },
  btoaBytes: {
    source: "runtime.rs",
    refusal: "btoa: expected a string. For bytes use bytesToBase64() from @oxy-hq/sdk"
  },
  atobPadding: {
    source: "runtime.rs",
    refusal: "atob: '=' may only appear as trailing padding"
  },
  atobLength: {
    source: "runtime.rs",
    refusal: "atob: invalid base64 length"
  },
  fetchInvalidUrl: {
    source: "host.rs",
    refusal: "invalid url: {e}"
  },
  fetchBlocked: {
    source: "host.rs",
    refusal: "fetch to '{url}' blocked by SSRF allowlist"
  },
  fetchInvalidHeaderName: {
    source: "host.rs",
    refusal: "InvalidFetchHeader: `{k}` is not a header name"
  },
  fetchInvalidHeaderValue: {
    source: "host.rs",
    refusal: "InvalidFetchHeader: the value of `{k}` is not a header value"
  },
  fetchTooLarge: {
    source: "host.rs",
    refusal: "response too large ({len} bytes > {max_bytes} cap)"
  },
  // The third state of `WriterCapability` (`host.rs`): the capability is on and
  // the slug still cannot name a schema. Gating on the boolean alone gave a
  // green test for an app whose `ctx.oltp` is closed in production, and the
  // gate-marker scan cannot catch it — this wording shares nothing with the
  // "has not declared the" family.
  slugCannotBackASchema: {
    source: "host.rs",
    refusal:
      "the capability is enabled, but this app's slug '{slug}' cannot back an {store} schema: " +
      "to do so a slug must start with a letter, be at most {max} characters, and use only " +
      "lowercase letters, digits and hyphens (a `_` is refused — it would collide with the " +
      "hyphenated form). A leading digit is a legal app slug but not a legal schema name. " +
      "Rename the app to one that qualifies."
  },
  oltpParamsNotArray: {
    source: "host.rs",
    refusal:
      "`params` must be an array of values. Pass positional arguments for $1, $2, … — e.g. [name, partySize]."
  },
  noDefaultDatabase: {
    source: "host.rs",
    refusal: "this project has no databases configured"
  },
  oltpUnsupportedColumn: {
    source: "postgres_tx/convert.rs",
    refusal:
      "result column `{name}` has Postgres type `{ty}`, which cannot be returned directly. Cast it to text in the SELECT list and parse it in your function — cast the whole expression, not the output name (`avg(qty)::text`, `amount::text`). Note `avg`/`sum` over any numeric type, and a bare decimal literal, are all `numeric`. (Supported as-is: bool, int2/4/8, float4/8, text/varchar/char/name, json/jsonb, uuid, timestamptz/timestamp, date, time.)"
  }
} as const satisfies Record<string, RefusalTemplate>;

/** One capability gate: the `FunctionCapabilities` field and the ops it refuses. */
export interface Gate {
  /** The `FunctionCapabilities` field in `host.rs`. */
  readonly hostField: GateField;
  /** The capability as the manifest and the refusal name it: `storage.write`. */
  readonly manifest: string;
  /** The host ops refused while the manifest lacks it. */
  readonly ops: readonly HostOp[];
}

/** A `FunctionCapabilities` field that gates ops, as the generated file names it. */
export type GateField = keyof typeof GATE_OPS;

/**
 * Each gate field's manifest name, in the struct's order. Written by hand:
 * the server has no such name to generate from. A field the generated file
 * has and this map lacks, or the reverse, does not compile.
 */
const GATE_MANIFEST = {
  secrets_write: "secrets.write",
  email_send: "email.send",
  notify_kinds: "notify",
  org_read: "org.read",
  platform_facts: "platform.facts",
  decisions: "decisions.enabled",
  storage_read: "storage.read",
  storage_write: "storage.write",
  oltp: "oltp.enabled",
  airhouse: "airhouse.enabled",
  events: "events",
  calls: "calls",
  customer_warehouse_writes: "customerWarehouseWrites",
  frontline_devices: "oxygen.frontline.devices",
  source_uploads: "oxygen.sourceUploads",
  llm: "llm.enabled"
} as const satisfies Record<GateField, string>;

/**
 * Every gate in `FunctionCapabilities`, in the struct's order. The ops come
 * from the generated `GATE_OPS`; the manifest names from `GATE_MANIFEST`.
 * `storage_read` and `storage_write` list `check_storage_capability`'s arms
 * (`copy` needs both); `customer_warehouse_writes` is decided per database by
 * `destination_write_policy`, after the `destinations` allowlist.
 * `storage_retention`, `fetch_max_bytes`, `events_writer` and
 * `source_upload_pipelines` are fields of the struct and deliberately absent:
 * they shape an allowed call, they never refuse one.
 */
export const GATES: readonly Gate[] = (Object.keys(GATE_MANIFEST) as GateField[]).map(
  (hostField) => ({
    hostField,
    manifest: GATE_MANIFEST[hostField],
    ops: GATE_OPS[hostField]
  })
);

/**
 * The globals the isolate does not define, as `oxyc`'s `isolate-global` lint
 * names them (`ABSENT_GLOBALS` in `sdk/cli/src/publish/function-lint.ts`).
 * `member` narrows an entry to `<name>.<member>`; an empty `member` is the
 * whole of `process.*`. The isolate's bootstrap defines `Response`, `btoa`,
 * `atob`, `console` and `__buildCtx` and nothing else (`runtime.rs`), so it has
 * no `crypto` global at all; the lint singles out `subtle` because that is what
 * an author reaches for, and `run()` removes the whole global as production
 * does.
 */
export const ABSENT_GLOBALS = [
  { name: "Buffer" },
  { name: "TextEncoder" },
  { name: "TextDecoder" },
  { name: "Blob" },
  { name: "File" },
  { name: "FormData" },
  { name: "crypto", member: "subtle" },
  { name: "process", member: "" }
] as const;

/**
 * `is_safe_outbound` on the server, the first-layer check every `ctx.fetch`
 * URL meets before anything is sent: the scheme, the host names refused by
 * name, and the suffixes an internal name ends with. The IP rules (loopback,
 * unspecified, private, link-local, broadcast, documentation, the shared
 * address space `100.64.0.0/10` and the other special-purpose ranges,
 * multicast, v4-mapped and embedded v6) are code, in `fetch-rules.ts`, held to
 * the host by the table both sides test against (`fetch-rules.cases.txt`).
 * What no unit test can reproduce is the second layer — a public name that
 * RESOLVES to a private address is caught at connect time by
 * `PublicOnlyDnsResolver` — so the context does not pretend to.
 */
export const FETCH_RULES = {
  scheme: "https",
  literalHosts: ["localhost", "ip6-localhost", "ip6-loopback"],
  internalSuffixes: [".localhost", ".internal", ".local", ".localdomain", ".svc", ".cluster.local"]
} as const;

/** The default `ctx.fetch` response ceiling, in bytes. Generated, from `HOST_LIMITS`. */
export const FETCH_MAX_BYTES = HOST_LIMITS.fetchMaxBytes;

/** Transactions one invocation may hold open at once. Generated, from `HOST_LIMITS`. */
export const MAX_OPEN_TRANSACTIONS = HOST_LIMITS.maxOpenTransactions;

/**
 * Notification kinds an app may not declare or send, kept for Oxygen's own
 * notices. Generated, from `HOST_LIMITS`.
 */
export const RESERVED_NOTIFY_KIND_PREFIX = HOST_LIMITS.reservedNotifyKindPrefix;

/** The longest `ctx.notify` `thread`. Generated, from `HOST_LIMITS`. */
export const MAX_NOTIFY_THREAD_CHARS = HOST_LIMITS.maxNotifyThreadChars;

/** `ctx.tasks.enqueue`'s limits: key and ref characters, delay, per invocation, live per app environment, and the shortest delay of an enqueue from a task's run. Generated, from `HOST_LIMITS`. */
export const TASK_LIMITS = {
  keyChars: HOST_LIMITS.maxTaskKeyChars,
  refChars: HOST_LIMITS.maxTaskRefChars,
  delaySeconds: HOST_LIMITS.maxTaskDelaySeconds,
  perInvocation: HOST_LIMITS.maxTaskEnqueuesPerInvocation,
  live: HOST_LIMITS.maxLiveTasks,
  taskRunDelaySeconds: HOST_LIMITS.minTaskRunEnqueueDelaySeconds,
  holdReasonChars: HOST_LIMITS.maxHoldReasonChars,
  minHoldSeconds: HOST_LIMITS.minHoldSeconds,
  maxHoldSeconds: HOST_LIMITS.maxHoldSeconds
} as const;

/**
 * How each dialect names itself in a refusal, and whether it parses
 * `ON CONFLICT`. `name` and `parsesOnConflict` are generated, from
 * `DIALECT_FACTS`. `opensTransactions` is written here: only the Postgres
 * connector opens a transaction. A dialect added to or removed from the
 * generated facts does not compile until this map follows.
 */
const OPENS_TRANSACTIONS = {
  clickhouse: false,
  postgres: true,
  duckdb: false
} as const satisfies Record<keyof typeof DIALECT_FACTS, boolean>;

export const DIALECTS = Object.fromEntries(
  (Object.keys(OPENS_TRANSACTIONS) as Dialect[]).map((dialect) => [
    dialect,
    { ...DIALECT_FACTS[dialect], opensTransactions: OPENS_TRANSACTIONS[dialect] }
  ])
) as {
  readonly [D in Dialect]: (typeof DIALECT_FACTS)[D] & {
    readonly opensTransactions: (typeof OPENS_TRANSACTIONS)[D];
  };
};

export type Dialect = keyof typeof DIALECT_FACTS;
