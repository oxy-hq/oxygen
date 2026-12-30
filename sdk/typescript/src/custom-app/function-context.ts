// Author-facing types for **Oxy Functions** — the server-side TypeScript
// handlers bundled inside a custom app (`functions/<name>.ts`, declared in
// `oxy-app.json`). Each function is `export default async (req, ctx) => Response`.
//
// The host assembles the `ctx` object when it builds the isolate, so it had no
// TypeScript counterpart. `OxyFunctionContext` below is that counterpart: it
// mirrors the host-provided `ctx.*` members one-for-one so function authors
// get autocomplete + type-checking. Import it as:
//
// ```ts
// import type { OxyFunctionContext, OxyFunctionRequest } from "@oxy-hq/sdk";
//
// export default async function notify(req: OxyFunctionRequest, ctx: OxyFunctionContext) {
//   const html = render(Welcome, { name });
//   const { messageId } = await ctx.email.send({ to, subject, html });
//   return Response.json({ ok: true, messageId });
// }
// ```

import type { OxyAppsApi, OxyCallerInfo } from "./apps-api";
import type { OxyEmailApi } from "./email-api";
import type { OxyFunctionDevice } from "./function-device";
import type { OxyPosition } from "./function-position";
import type { LlmContentBlock } from "./llm-blocks";
import type { OxyMathApi } from "./math-api";
import type { OxyFunctionTaskMembers } from "./tasks-api";

export type { EmailAttachment, EmailSendInput, EmailSendResult, OxyEmailApi } from "./email-api";

export type { OxyFunctionDevice } from "./function-device";
export type { OxyPosition } from "./function-position";
export type { OxyMathApi } from "./math-api";

// ── Request ──────────────────────────────────────────────────────────────────

/**
 * The request passed as the first argument to a function's default export.
 *
 * The host builds this as `{ method, headers, body }` (`req_json` in
 * `runtime.rs`). It is intentionally *not* a full Web `Request`: the body
 * arrives as a string, so parse it yourself — `JSON.parse(req.body || "{}")`
 * — and there is no `.json()`, no `url`, and no `Headers` object.
 */
export interface OxyFunctionRequest {
  /**
   * HTTP method of the triggering request, upper-case (`"POST"`, `"GET"`).
   * A scheduled or Airway run has no real request and reports `"POST"`.
   */
  method: string;
  /**
   * The headers the function is allowed to see, keyed by **lower-case** name.
   *
   * The host drops everything that is not on its passthrough list and not
   * `x-*`, plus its own `x-oxy-*` prefix and a blocked list; a header sent
   * twice collapses to its **first** value, and one whose bytes are not UTF-8
   * is dropped rather than lossily decoded. A scheduled or Airway run has no
   * headers, so this is `{}` — never absent.
   */
  headers: Record<string, string>;
  /** Raw request body as received (JSON string for a JSON POST). */
  body: string;
}

// ── ctx sub-APIs (mirror `__buildCtx`) ────────────────────────────────────────

/** A single row from a `ctx.query` / `ctx.queryStream` result. */
export type OxyFunctionRow = Record<string, unknown>;

/** One org team the caller belongs to, as reported by {@link OxyFunctionUser.teams}. */
export interface OxyOrgTeam {
  id: string;
  name: string;
}

/**
 * Who — or what — invoked this function.
 *
 * `"system"` means **no caller to attribute this to** — not necessarily "no
 * human caused it". A schedule tick, an Airway transform step, and an operator's
 * manual *Run now* all take this path: they run under the org owner's `id` (the
 * invocation record needs a real user FK) with every caller field absent. So on
 * a manual run a person really did click, and there is still no way to reach
 * them; the platform does not carry the triggering operator through the job
 * queue.
 *
 * Any branch that emails "the person who clicked" or renders a personal view
 * must check this rather than sniff the synthetic `email` — and must have a
 * sensible answer for the case where there is nobody to send to.
 */
export type OxyIdentityKind = "user" | "system" | "device";

/**
 * Identity of the invoking user (route) or the system identity (schedule,
 * Airway step, or a manual job run).
 *
 * Assembled server-side on every invocation from the authenticated session —
 * **nothing on it is client-supplied**, which is the entire reason to read
 * identity here instead of from the request body. Note that the client-side
 * `useShellContext()` is a different thing and is not verified identity.
 */
export interface OxyFunctionUser {
  /**
   * `users.id`. On a `"system"` invocation this is the org owner's id and not a
   * caller — check {@link kind} before attributing anything to it.
   */
  id: string;
  /**
   * Their email; `schedule+<fn>@system.oxy` when {@link kind} is `"system"`; and
   * **`null` for a frontline worker** — a crew member enrolled by PIN on a shared
   * device has no mailbox, and the platform stores none rather than inventing
   * one. That null is the one field that tells the crew from the office inside
   * a function, because a worker can never hold org membership (see
   * `orgRole`, which is absent for them too). Treat it as `string | null` in
   * app logic; it was typed `string` before the crew existed.
   */
  email: string | null;
  /**
   * The org that owns this app — the tenant boundary for anything the function
   * reads or writes.
   *
   * Servers before 2026-08-21 mistakenly sent this as `org_id`, so `orgId` read
   * `undefined` there; both keys are populated now. If your function filters SQL
   * on it, that is exactly the bug to re-check.
   */
  orgId: string;
  /** Display name. Absent on a `"system"` invocation. User-controlled free text —
   *  fine for a greeting or an audit row, never a key, and escape it before it
   *  reaches HTML or SQL. */
  name?: string;
  /** Avatar URL. Absent when unset or on a `"system"` invocation. */
  picture?: string;
  /**
   * The caller's role **within this app**, derived server-side from app
   * membership (with org-owner / Oxy-staff break-glass). Absent when they hold
   * no membership.
   *
   * This is the value to gate a privileged surface on — it cannot be forged by
   * the client, unlike a query param or a client-side flag:
   *
   * ```ts
   * if (ctx.user.appRole !== "admin") {
   *   return Response.json({ error: "forbidden" }, { status: 403 });
   * }
   * ```
   *
   * Note it is deliberately NOT the org role: an app admin administers one app
   * without holding org-Admin (which also carries billing and member management).
   *
   * A `"system"` invocation runs under the org owner, so this reads `"admin"`
   * there — a schedule carries owner authority by construction. Add a
   * {@link kind} check when a surface must be human-only.
   */
  appRole?: "admin" | "member";
  /**
   * The caller's role in the owning **org**. Absent when they reach the app
   * without an org membership (Oxy staff on break-glass) or on a `"system"`
   * invocation.
   *
   * Informational, not a gate — org standing and app standing are separate
   * rings. Use it to explain ("ask your org admin to connect a warehouse"), to
   * label, or to route; gate on {@link appRole}.
   */
  orgRole?: "owner" | "admin" | "member";
  /**
   * The org teams the caller belongs to, name-sorted, and scoped to this app's
   * org — teams they hold in other orgs are never reported. Empty when they
   * belong to none.
   *
   * Optional because a server older than 2026-08-21 does not send it: use
   * `ctx.user.teams?.some(...)`, never `ctx.user.teams.some(...)`, or the
   * function throws on that server rather than degrading.
   *
   * Useful for *shaping* a view (default the Finance team to the finance tab).
   * Not a permission: a team only grants anything on an app through an app team
   * grant, which is already folded into {@link appRole}. Gating on a team name
   * invents a permission the platform cannot revoke.
   */
  teams?: OxyOrgTeam[];
  /**
   * Whether there is a caller to attribute this invocation to.
   *
   * On a current server this is exact — `ctx.user.kind === "system"` is the
   * check.
   *
   * Optional for the same reason as {@link teams}: a server older than
   * 2026-08-21 does not send it. Note there is no safe *inference* to fall back
   * on, in either direction — `=== "system"` reads `false` for a cron tick, and
   * `!== "user"` reads `true` for a real person. An older server genuinely
   * cannot tell you.
   *
   * So if you must support one, don't infer: a schedule invokes the function
   * with the `input` you configured on it, which is yours to mark.
   *
   * ```ts
   * const body = JSON.parse(req.body || "{}");
   * const isSystem = ctx.user.kind ? ctx.user.kind === "system" : body._trigger === "schedule";
   * ```
   */
  kind?: OxyIdentityKind;
  /**
   * Which device called, when {@link kind} is `"device"`; absent otherwise.
   * See {@link OxyFunctionDevice}.
   */
  device?: OxyFunctionDevice;
  /**
   * Where the caller may act, derived by the platform from their assignments
   * — a system invocation or an app
   * admin everywhere; a holder of an org-wide position everywhere; an
   * assigned person exactly their places; an unassigned org member
   * everywhere and an unassigned frontline worker nowhere. Apply it with
   * `@oxy-hq/sdk/ops` (`requireReach`, `predicate`); tighten it if the app
   * needs to, never widen it. A lookup failure lands on nowhere.
   */
  reach: OxyReach;
  /**
   * The org positions the caller holds, name-sorted, from the same read as
   * {@link reach}; `[]` for none, a system run and a device. Optional: a
   * server older than the field omits it. Test it with `holdsPosition`
   * (`@oxy-hq/sdk/ops`). See {@link OxyPosition}.
   */
  positions?: OxyPosition[];
}

/** `ctx.user.reach` — see {@link OxyFunctionUser.reach}. */
export interface OxyReach {
  everywhere: boolean;
  /** Why everywhere, when it is; `null` when scoped or nowhere. */
  via: "system" | "app-admin" | "org-wide-position" | "org-member" | null;
  /** The caller's assigned location ids, in id order; empty when none. */
  locations: string[];
}

/** Result of a `ctx.fetch` call. */
export interface OxyFetchResult {
  status: number;
  /** Response body, decoded per the requested {@link OxyFetchInit.encoding}. */
  body: string;
  /** Echoes how `body` was encoded (`"utf8"` unless base64 was requested). */
  encoding?: "utf8" | "base64";
  /**
   * The response headers, by lowercase name. A header sent more than once
   * (`link`, `vary`) is one entry with its values joined by `", "`.
   * `set-cookie`, hop-by-hop headers (`connection`, `transfer-encoding`, …),
   * proxy headers (`via`, `proxy-*`) and values whose bytes are not UTF-8 are left
   * out, and the whole object is capped at 16 KiB of names and values (a
   * header that would pass it is left out, never cut; the call still
   * succeeds). A held write's 409 has `{}`.
   *
   * Optional: a server older than January 2027 does not send it. Read
   * `res.headers?.["retry-after"]` and treat `undefined` as "not sent".
   */
  headers?: Record<string, string>;
}

/**
 * `init` for `ctx.fetch` — the standard `RequestInit` fields the host honours
 * (`method`, `headers`, `body`) plus how to decode the response.
 */
export type OxyFetchInit = RequestInit & {
  /**
   * How to decode the response body. `"utf8"` (default) is **lossy for
   * binary** — every non-UTF-8 byte becomes U+FFFD, so a fetched PDF/PNG comes
   * back corrupt. Pass `"base64"` for any binary response, e.g. to hand it
   * straight to an email attachment.
   */
  encoding?: "utf8" | "base64";
};

/**
 * `ctx.warehouse.*` — one of the app's configured databases by name.
 *
 * The writes require the database in the function's `destinations` allowlist;
 * `query` does not, because that allowlist is about modifying a project's
 * warehouse, and a `postgres_managed` database resolves the read-only analyst
 * for every caller regardless.
 *
 * **Shape: the customer's warehouse — read it, don't write it.** Writes to a
 * customer warehouse (anything but `airhouse` / `airhouse_managed`) are refused
 * unless the function names the database in `customerWarehouseWrites` with a
 * reason. Facts your app records go to `ctx.airhouse`, records it edits to
 * `ctx.oltp`, files to `ctx.storage`.
 */
export interface OxyWarehouseApi {
  /**
   * Read from a named database.
   *
   * `ctx.query` only ever reaches the project's DEFAULT database, so this is
   * how an app reads its own per-org OLTP store, which sits beside whatever
   * warehouse the project analyses.
   */
  query(database: string, sql: string): Promise<{ rows: OxyFunctionRow[]; truncated: boolean }>;
  insert(database: string, table: string, rows: OxyFunctionRow[]): Promise<unknown>;
  exec(database: string, sql: string): Promise<unknown>;
  /**
   * Insert rows, updating any whose `conflictColumns` already exist.
   *
   * Compiles to `INSERT … ON CONFLICT … DO UPDATE`, which only Postgres and
   * DuckDB parse, and which needs a primary key or unique constraint on
   * `conflictColumns`. On any other warehouse — ClickHouse, Snowflake, BigQuery,
   * MySQL — the call is refused by name before anything is sent; use `exec` with
   * that warehouse's own upsert statement instead. Airhouse (DuckLake) tables
   * carry no such constraint, so there the engine refuses it.
   */
  upsert(
    database: string,
    table: string,
    rows: OxyFunctionRow[],
    conflictColumns: string[]
  ): Promise<unknown>;
}

/**
 * `ctx.events` — publish an app event. See {@link OxyEventsApi.publish}.
 * On an OLTP transaction handle (`tx.events`) the publish joins the
 * transaction: it is delivered only if the transaction commits.
 */
export interface OxyEventsApi {
  /**
   * Publish `type` (a bare name declared in this function's `events.publish`).
   * `key` is required and stable: a repeated publish with the same type and key
   * is the same event, with the same id. `delaySeconds` (up to 24 hours) holds
   * delivery back.
   */
  publish<T>(
    type: string,
    data: T,
    options: { key: string; delaySeconds?: number }
  ): Promise<{ eventId: string }>;
}

/**
 * What a table event's `data` holds: one DuckLake snapshot that inserted into
 * or deleted from the watched table. `inserted` and `deleted` are row-image
 * counts; an update is a pre-image (in `deleted`) and a post-image (in
 * `inserted`) of one row and is also counted once in `updated`. `rows` is there when the change is at most
 * 1,000 rows and 64 KB together; past that, read them with
 * {@link OxyTablesApi.changes}. `backfill` marks the one synthetic event
 * `oxyc events resync --backfill` queues (no rows).
 */
export interface OxyTableChangeData {
  snapshotId: number;
  inserted: number;
  deleted: number;
  /** Updates, each counted once here and once in `inserted` and `deleted` (an update is a pre- and post-image of one row). */
  updated: number;
  rows?: { inserted: Array<Record<string, unknown>>; deleted: Array<Record<string, unknown>> };
  backfill?: boolean;
}

/** A table event: type `table:<table as written in on>`, source `/tables/<table>`. */
export type OxyTableChange = OxyEvent<OxyTableChangeData>;

/** One page of what a table event's snapshot changed. */
export interface OxyTableChangePage {
  inserted: Array<Record<string, unknown>>;
  deleted: Array<Record<string, unknown>>;
  /** More rows beyond this page, on either side. */
  hasMore: boolean;
}

/**
 * `ctx.tables` — read what a table event changed. Answers only inside the
 * function a table change started, and only for that event.
 */
export interface OxyTablesApi {
  /**
   * The rows `event`'s snapshot changed, ordered by row id so paging is
   * stable. `limit` (default and maximum 10,000) applies to inserted and
   * deleted separately; ask again with `offset` while `hasMore`. An expired
   * snapshot is an error.
   */
  changes(
    event: { id: string },
    options?: { limit?: number; offset?: number }
  ): Promise<OxyTableChangePage>;
}

/** The handle `ctx.oltp.tx` passes: an {@link OxyTransaction} that can also publish events. */
export interface OxyOltpTransaction extends OxyTransaction {
  /** Publishes within this transaction (OLTP only; a warehouse transaction has none). */
  events: OxyEventsApi;
}

/** An event as a listener receives it: a CloudEvents envelope plus Oxy extensions. */
export interface OxyEvent<T = unknown> {
  specversion: "1.0";
  /** Platform event id: UUIDv5 of (org, environment, type, key). */
  id: string;
  /** `<publisher-slug>/<name>`, e.g. `locations/statement.uploaded`; `table:<table>` for a table change. */
  type: string;
  /** `/apps/<publisher-slug>`; `/tables/<table>` for a table change. */
  source: string;
  /** RFC 3339 timestamp of the publish. */
  time: string;
  dataschema: string | null;
  data: T;
  key: string;
  environment: string;
  invocation: string | null;
  actor: string | null;
  causationid: string | null;
  rootid: string;
  depth: number;
}

/** Delivery facts on `ctx.delivery`, set only on an event run. */
export interface OxyDeliveryInfo {
  attempt: number;
  maxAttempts: number;
  listener: string;
}

/**
 * The handle `ctx.tx` and `ctx.oltp.tx` pass to your callback — a pinned
 * connection with an open transaction.
 *
 * Both methods take **bound parameters** (`$1`, `$2`, …). Never build SQL by
 * concatenating request data: `ctx.warehouse.exec` takes a bare string, but a
 * transaction exists for surfaces that accept end-user input, and placeholders
 * are the only thing that makes that safe.
 *
 * The handle is live only for the duration of the callback. Using it after the
 * callback returns throws — it is not a connection you can stash.
 */
export interface OxyTransaction {
  /** Run a row-returning statement (including `INSERT … RETURNING`). */
  query(sql: string, params?: unknown[]): Promise<OxyFunctionRow[]>;
  /** Run a statement for its effect; resolves to the number of rows affected. */
  exec(sql: string, params?: unknown[]): Promise<number>;
}

/**
 * **Shape: records your app edits** — current state that needs constraints or
 * transactions: a booking, a shift assignment, a template, a count. What
 * happened (history that will not change) goes to `ctx.airhouse`; bytes go to
 * `ctx.storage`.
 *
 * `ctx.oltp` — read and WRITE the app's OWN per-org OLTP schema (`app_<writer>`)
 * on the managed Postgres tenant, and nothing else.
 *
 * This is the write half `ctx.warehouse` cannot give an app: for a
 * `postgres_managed` database `ctx.warehouse` resolves the read-only analyst
 * (org-wide read, the org's `raw_*` extracts included), so a write authenticates
 * and then fails `permission denied`. `ctx.oltp` resolves the app's **writer**
 * role instead — DML rights scoped to the one `app_<writer>` schema, so it is
 * narrower on reads (no `raw_*`) and finally writable.
 *
 * Gated by the fail-closed `oltp` manifest capability (`"oltp": { "enabled":
 * true }`) — a pure gate. The target schema is derived from the app's own slug
 * (`oltp-bookings` → `app_oltp_bookings`), never named in the manifest, so a
 * manifest cannot point `ctx.oltp` at another app's schema. The store must be
 * provisioned first (ask whoever operates the org). No database name is passed —
 * the app's own store is implicit.
 *
 * Both methods take **bound parameters** (`$1`, `$2`, …). Never build SQL by
 * concatenating request data — a booking form is exactly the surface that takes
 * end-user input, and placeholders are the only thing that makes it safe. Each
 * call auto-commits; a failed statement rolls back.
 *
 * **Cost:** each call opens its own connection to the tenant (a TCP + TLS
 * handshake, and a wake-up if the compute was idle) and its own transaction, so
 * a per-row loop pays that per row. Prefer one statement over many — a
 * multi-row `INSERT`, an `INSERT … SELECT`, or `INSERT … RETURNING` to avoid a
 * follow-up read — or run several inside one `ctx.oltp.tx`, which holds a single
 * connection. Reach for `ctx.oltp` a handful of times per request, not in a hot
 * loop.
 *
 * ```ts
 * const [row] = await ctx.oltp.query(
 *   "INSERT INTO bookings (name, party_size) VALUES ($1, $2) RETURNING id",
 *   [name, partySize],
 * );
 * ```
 */
export interface OxyOltpApi {
  /** Run a row-returning statement (including `INSERT … RETURNING`). */
  query(sql: string, params?: unknown[]): Promise<OxyFunctionRow[]>;
  /** Run a statement for its effect; resolves to the number of rows affected. */
  exec(sql: string, params?: unknown[]): Promise<number>;
  /**
   * Run several statements as one transaction on one connection: commits when
   * `fn` resolves, rolls back when it throws, and rethrows your error. The same
   * handle and rules as `ctx.tx` — let a failed statement's error propagate —
   * without naming a database: the app's own store is implicit.
   *
   * ```ts
   * await ctx.oltp.tx(async (tx) => {
   *   await tx.exec("UPDATE shifts SET status = 'closed' WHERE id = $1", [shiftId]);
   *   await tx.exec("INSERT INTO shift_notes (shift_id, body) VALUES ($1, $2)", [shiftId, note]);
   * });
   * ```
   */
  tx<T>(fn: (tx: OxyOltpTransaction) => Promise<T> | T): Promise<T>;
}

/**
 * **Shape: facts — what happened, which will not change**: an order, a completed
 * checklist, a delivery, a reading. `ctx.airhouse` appends them to your app's own
 * schema in the workspace's Airhouse, where the analytics agent, semantic views
 * and other apps read them as history. Records your app edits in place belong in
 * `ctx.oltp`; files in `ctx.storage`.
 *
 * Gated by the fail-closed `airhouse` manifest capability (`"airhouse": {
 * "enabled": true }`), a pure gate: the schema is `app_<writer>`, derived from
 * the app's slug (`store-ops` → `app_store_ops`) and exposed as `schema`. Writes
 * run **as the app**, whoever invoked the function — a schedule, a webhook and a
 * click write the same way.
 *
 * Every statement is checked before it is sent. Reads may name any schema;
 * writes must target `<schema>.<table>`; `exec` runs no DDL — declare tables in
 * `airhouseMigrations` files, which run once at publish. One statement per call.
 *
 * Airhouse is DuckLake: **no primary keys, UNIQUE, indexes or foreign keys**, and
 * no bound parameters. Give every fact the id its source assigned and a
 * `recorded_at`, append a correction as a new fact instead of updating, and keep
 * one row per id when reading — a retried function can append twice:
 *
 * ```ts
 * await ctx.airhouse.append("checklist_completions", [
 *   { completion_id: id, store_guid: store, recorded_at: new Date().toISOString() },
 * ]);
 *
 * const { rows } = await ctx.airhouse.query(`
 *   SELECT * FROM ${ctx.airhouse.schema}.checklist_completions
 *   QUALIFY row_number() OVER (PARTITION BY completion_id ORDER BY recorded_at DESC) = 1
 * `);
 * ```
 */
export interface OxyAirhouseApi {
  /** `app_<writer>` when the function declares the capability, else `null`. */
  readonly schema: string | null;
  /** Read, from any schema. Capped like `ctx.warehouse.query`; `truncated` says the cap cut rows. */
  query(sql: string): Promise<{ rows: OxyFunctionRow[]; truncated: boolean }>;
  /**
   * Append rows to `<schema>.<table>`. Pass the bare table name; every row must
   * carry the first row's columns. Values are sent as literals, safely quoted.
   * Resolves to the number of rows sent.
   */
  append(table: string, rows: OxyFunctionRow[]): Promise<number>;
  /**
   * One write statement against your own schema: a `DELETE` for retention or
   * erasure, an `INSERT … SELECT` deriving facts from other facts. Nothing is
   * bound, so never interpolate request data here — that is what `append` is for.
   */
  exec(sql: string): Promise<void>;
}

/**
 * `ctx.secrets` — write app-scoped secrets (gated by the `secrets.write` capability).
 *
 * **Credentials only — not state.** A secret is for a value you authenticate
 * with, like a rotated token. A cursor, a counter or a JSON blob that changes
 * between runs is a record: keep it in `ctx.oltp`.
 *
 * Outside production `set` writes the environment's own value of the key,
 * never production's, and is refused for a key this run's `ctx.env` read from
 * production through its `"shared": true` fallback.
 */
export interface OxySecretsApi {
  set(key: string, value: string): Promise<void>;
}

/**
 * `ctx.crypto` — HMAC signing and verification, and a constant-time compare.
 * **Synchronous**: pure CPU inside the isolate, so these skip the host-call
 * channel and there is nothing to `await`. Mirrors `crypto` in `__buildCtx`
 * (`runtime.rs`); the three members here are the three the host binds.
 *
 * `key` and `data` are read as UTF-8 — every webhook scheme in the wild signs a
 * UTF-8 base string with a UTF-8 secret (GitHub the body, Slack `v0:ts:body`,
 * Stripe `ts.body`) — so there is deliberately no per-argument encoding knob.
 *
 * Who controls an input decides what its absence does. An unset or empty `key`,
 * or an unknown `algorithm` / `encoding`, is the author's mistake and **throws**.
 * A `signature` that is absent or will not decode is the caller's, and returns
 * **`false`** — throwing would turn a forged request into a 500. Both sides of
 * `timingSafeEqual` are symmetric, so an absent or empty side is `false` and
 * never a throw: with the secret unset, every request is rejected.
 */
export interface OxyCryptoApi {
  /**
   * The digest of `data` under `key`, as a string in `encoding`. For signing an
   * **outbound** request; `verifyHmac` is the inverse direction.
   */
  hmac(input: OxyHmacInput): string;
  /**
   * Whether `signature` is the digest of `data` under `key`, compared in
   * constant time. Strip the provider's prefix first (`sha256=`, `v0=`) and
   * pass the bare digest — prefix formats are per-provider. A header the caller
   * omitted can be passed as-is: absent is `false`, not a throw.
   */
  verifyHmac(input: OxyVerifyHmacInput): boolean;
  /**
   * Constant-time equality for a plain shared secret where there is no HMAC.
   * Use it, not `===`, for any secret comparison: `===` short-circuits at the
   * first differing byte and leaks the secret one byte at a time to anyone who
   * can time the endpoint. `false` when either side is absent or empty.
   */
  timingSafeEqual(a: string | null | undefined, b: string | null | undefined): boolean;
}

/** The inputs `ctx.crypto.hmac` and `ctx.crypto.verifyHmac` share. */
export interface OxyHmacInput {
  /** `"sha256"` (default) or `"sha512"`. Anything else throws. */
  algorithm?: "sha256" | "sha512";
  /**
   * The secret, from configuration (`ctx.env.…`), never from the request.
   * Required and non-empty: an absent one throws rather than signing with `""`
   * or the literal `"undefined"` — keys an attacker guesses as easily as you do.
   */
  key: string;
  /** The base string to sign — for a webhook, the body or `v0:{ts}:{body}`. */
  data: string;
  /** How the digest is written (`hmac`) or read (`verifyHmac`): `"hex"` (default) or `"base64"`. */
  encoding?: "hex" | "base64";
}

/** `ctx.crypto.verifyHmac`'s input: {@link OxyHmacInput} plus the signature to check. */
export interface OxyVerifyHmacInput extends OxyHmacInput {
  /**
   * The bare digest the caller sent, provider prefix (`sha256=`, `v0=`) already
   * stripped. Attacker-controlled, so a header the caller omitted may be passed
   * as-is: absent, or not decodable in `encoding`, is `false`, never a throw.
   */
  signature: string | null | undefined;
}

/** `ctx.semantic` — airlayer-compiled semantic queries (inherits the pre-agg fast path). */
export interface OxySemanticApi {
  /**
   * Run a semantic query. `scope: "reach"` pins it server-side to the
   * caller's `ctx.user.reach`: one `in` filter per view the query names whose
   * primary entity is bound to the org's locations registry, over the keys the
   * caller's places carry in that system. A caller who reaches everywhere is
   * left alone; a query naming no bound view is refused rather than answered
   * whole.
   */
  query(spec: Record<string, unknown> & { scope?: "reach" }): Promise<unknown>;
}

/** `ctx.airway` — seed/await an Airway ELT pipeline run. */
export interface OxyAirwayApi {
  run(pipelineRef: string, variables?: Record<string, unknown> | null): Promise<{ runId: string }>;
}

// ── Email ─────────────────────────────────────────────────────────────────────

// ── Notify ────────────────────────────────────────────────────────────────────

/**
 * Who a notification is for. Name people, never addresses — the platform knows
 * how to reach each one (inbox, push, email, Slack) and never hands the app
 * an address.
 *
 * - `{ userId }` — one person: `ctx.user.id`, or an id from `ctx.org.people()`.
 * - `{ role, location? }` — whoever holds a position (`role_id`, or the exact
 *   `role_name` from `ctx.org.assignments()`), at one place when `location`
 *   (a `ctx.org.places()` id) is given.
 * - `{ team }` — every member of an org team (`ctx.user.teams[].id`).
 *
 * Only people who can reach the app are told; a target that reaches nobody
 * comes back in {@link NotifyResult.skipped} rather than failing the call.
 */
export type NotifyTarget =
  { userId: string } | { role: string; location?: string } | { team: string };

/** Input to `ctx.notify`. */
export interface NotifyInput {
  /** One target or up to 50. Distinct people, at most 500 per call. */
  to: NotifyTarget | NotifyTarget[];
  /**
   * What kind of notification this is — `list_overdue`, `delivery_received`.
   * Must be declared under this function's `notify.kinds` in `oxy-app.json`:
   * a kind is what a person mutes, and a kind declared `critical` cannot be
   * muted. 1–64 lowercase letters, digits, `_`, `-`, `.`.
   */
  kind: string;
  /** What a phone shows. Plain text, ≤200 characters. Required. */
  title: string;
  /** More detail. Plain text, ≤2,000 characters. */
  body?: string;
  /**
   * Where tapping it lands — a path INSIDE the app (`/lists/42`). The
   * platform turns it into the right URL per surface: relative in the inbox,
   * absolute in an email or Slack message, on the environment's own host.
   */
  link?: string;
  /**
   * Also email the people who have a mailbox (frontline crew have none).
   * `true` sends a platform email built from `title`, `body` and `link`;
   * an object supplies your own subject and/or body (render a template with
   * `render` from `@oxy-hq/sdk/email`). Omit for no email.
   */
  email?: true | { subject?: string; html?: string; text?: string };
  /**
   * Also DM each person in the org's Slack, when the org connected it: the
   * account they linked, or else the one with their Oxygen email (looked up
   * once). Frontline crew are reached only through a link they made.
   */
  slack?: boolean;
  /**
   * Make the call safe to retry for 30 days: a second call with the same key,
   * in the same app and environment, tells nobody and resolves to the first
   * call's result with `deduplicated: true`. Name the event (`overdue:${id}`).
   */
  idempotencyKey?: string;
  /**
   * Group notifications about one thing — `store:${storeId}`, `order:${id}`.
   * Inboxes collapse a thread into its newest notification, and a phone
   * stacks it (iOS `thread-id`, Android `tag`). ≤128 characters. Stored only
   * as a hash, so it may name your own records; items carry the hash as
   * `thread`.
   */
  thread?: string;
}

/** What `ctx.notify` did. */
export interface NotifyResult {
  /** The notification's id (one id for everyone it reached). */
  notificationId: string;
  /** How many distinct people it was written to. */
  recipients: number;
  /** Targets that reached nobody, as you named them, with why. */
  skipped: {
    target: NotifyTarget;
    reason: "not_in_audience" | "no_one_holds_it" | "empty_or_unknown_team";
  }[];
  /** An earlier call with the same `idempotencyKey` answered; nobody new was told. */
  deduplicated: boolean;
  /** Outside production only: the environment that redirected it (`"staging"`). */
  environment?: string;
  /**
   * Outside production only: the one person it reached — the verified human
   * caller. A system run (a schedule) is refused there, never redirected.
   */
  deliveredTo?: string[];
  /** Outside production only: how many people production would have told. */
  wouldReach?: number;
  /** A production run reading a branch holds the call: nobody was told. */
  held?: boolean;
}

// ── Storage ───────────────────────────────────────────────────────────────────

/** Input to `ctx.storage.getUploadUrl`. */
export interface StorageUploadUrlInput {
  /**
   * Destination path inside the app's silo, e.g. `"uploads/q1-report.pdf"`.
   * Segments are sanitized server-side and cannot escape the silo. Omit to use
   * `filename`, which is placed under `uploads/`.
   */
  pathname?: string;
  /** Shorthand for `pathname: "uploads/<filename>"`. */
  filename?: string;
  /** MIME type; bound into the presigned PUT signature. Inferred when omitted. */
  contentType?: string;
  /**
   * Exact byte length of the upload, bound into the signature — S3 rejects a
   * body of any other size. Capped by the server's upload ceiling (100 MiB by
   * default).
   */
  contentLength: number;
  /** Presign lifetime in seconds (default 900; max 604800 — SigV4's own limit). */
  expiresInSeconds?: number;
}

/** A minted presigned upload. */
export interface StorageUploadUrl {
  /** Presigned PUT — the browser uploads the file bytes directly to this URL. */
  url: string;
  /**
   * The stored key. Record it (e.g. on a row in your warehouse) — it is how you
   * fetch, list or link to the asset later. A random suffix is added so two
   * people uploading `report.pdf` don't collide.
   */
  key: string;
  /** ISO-8601 expiry of the presigned URL. */
  expiresAt: string;
  /**
   * Retention tag for this key, present only when your app declares a matching
   * `storage.retention` rule in `oxy-app.json` (e.g. `"oxy-ttl=30d"`).
   *
   * **When present, the upload MUST send it as the `x-amz-tagging` header** — it
   * is bound into the signature, so omitting it fails the PUT with a signature
   * mismatch rather than storing an untagged object:
   *
   * ```ts
   * const { url, tagging } = await ctx.storage.getUploadUrl({ ... });
   * await fetch(url, {
   *   method: "PUT",
   *   body: file,
   *   headers: {
   *     "Content-Type": file.type,
   *     ...(tagging ? { "x-amz-tagging": tagging } : {}),
   *   },
   * });
   * ```
   *
   * Signing it is deliberate: a browser that could drop the header could opt any
   * upload out of the app's own retention policy.
   */
  tagging?: string;
}

/** A minted presigned download. */
export interface StorageDownloadUrl {
  url: string;
  expiresAt: string;
}

/** One asset in the app's silo. */
export interface StorageObject {
  key: string;
  size: number;
  contentType?: string | null;
  /** ISO-8601. */
  lastModified?: string | null;
}

/** One page of {@link OxyStorageApi.list}. */
export interface StorageListPage {
  objects: StorageObject[];
  /** Pass back as `cursor` to fetch the next page; `null` when complete. */
  cursor: string | null;
  hasMore: boolean;
}

/** Options for {@link OxyStorageApi.put}. */
export interface StoragePutOptions {
  /** MIME type. Inferred from the pathname's extension when omitted. */
  contentType?: string;
  /**
   * How `body` is encoded. `"base64"` is what makes **binary** generated assets
   * (PDF, PNG, Parquet) possible — a UTF-8 string would corrupt them.
   */
  encoding?: "utf8" | "base64";
  /** Append a short random component before the extension to avoid collisions. */
  addRandomSuffix?: boolean;
  /**
   * Replace an existing asset at this path. Defaults to `false` — writing over
   * an asset by accident is worse than an error, so this is opt-in.
   */
  allowOverwrite?: boolean;
  /** `Cache-Control: max-age=<seconds>` stored on the object. */
  cacheControlMaxAge?: number;
}

/** Result of a `put` (and of `copy`). */
export interface StoragePutResult {
  key: string;
  size: number;
  contentType: string;
}

/**
 * `ctx.storage` — this app's **asset store**, covering both kinds of file an app
 * produces, in one silo (`customer-app-storage/<app_id>/`):
 *
 * - **Uploaded** — a human picks a file; `getUploadUrl` mints a presigned PUT and
 *   the browser uploads **straight to S3**, so uploads aren't bounded by the
 *   request-body limit and the bytes never pass through your function.
 * - **Generated** — your function produces the file (a rendered PDF, a CSV
 *   export, a chart PNG) and writes it with `put`, using
 *   `{ encoding: "base64" }` for binary.
 *
 * Gated by the fail-closed `storage.read` / `storage.write` capabilities in
 * `oxy-app.json`. Every asset is private; reads are always presigned and
 * time-boxed. Keys are confined to your app — another app's key is rejected.
 *
 * Outside production (`ctx.channel !== "production"`) the store is the
 * environment's own silo, `customer-app-storage/<app_id>~<env>/`: writes,
 * `delete` and `copy`'s destination land there and never in production's;
 * `get`, `head`, `getDownloadUrl` and `copy`'s source read it first, then
 * production's same key, read-only; `list` lists the environment's silo alone.
 * Without `allowOverwrite`, a key production holds counts as existing there.
 * The environment's silo has its own size cap and its objects expire after 30
 * days.
 *
 * ```ts
 * // Uploaded: mint a URL, browser PUTs to it, then record `key`.
 * const { url, key } = await ctx.storage.getUploadUrl({
 *   filename: "q1-report.pdf", contentType: "application/pdf", contentLength: size,
 * });
 *
 * // Generated: write a CSV your function just built.
 * const { key } = await ctx.storage.put("generated/jan.csv", csv);
 *
 * // Either way: email a link that outlives the request.
 * const { url: link } = await ctx.storage.getDownloadUrl(key, {
 *   expiresInSeconds: 604800, download: true,
 * });
 * ```
 */
export interface OxyStorageApi {
  /** Mint a presigned PUT for a browser upload (requires `storage.write`). */
  getUploadUrl(input: StorageUploadUrlInput): Promise<StorageUploadUrl>;
  /**
   * Mint a presigned GET (requires `storage.read`). `download: true` forces a
   * save-as via `Content-Disposition`, which is what an emailed link wants.
   */
  getDownloadUrl(
    key: string,
    opts?: { expiresInSeconds?: number; download?: boolean }
  ): Promise<StorageDownloadUrl>;
  /**
   * Write a generated asset (requires `storage.write`). Capped at 6 MiB — for
   * anything larger, mint a presigned upload URL and stream to it.
   */
  put(pathname: string, body: string, opts?: StoragePutOptions): Promise<StoragePutResult>;
  /** Read an asset back; `null` when absent (requires `storage.read`). */
  get(
    key: string,
    opts?: { encoding?: "utf8" | "base64" }
  ): Promise<{ body: string; contentType: string | null; size: number; encoding: string } | null>;
  /** Metadata without the body; `null` when absent (requires `storage.read`). */
  head(key: string): Promise<StorageObject | null>;
  /**
   * One page of assets (requires `storage.read`). Paginated deliberately — pass
   * the returned `cursor` back to walk a large silo without loading it all.
   */
  list(opts?: { prefix?: string; limit?: number; cursor?: string }): Promise<StorageListPage>;
  /**
   * Delete one or many assets (requires `storage.write`). Idempotent — deleting
   * an absent key is a no-op success. `deleted` is the number of keys **accepted**
   * for deletion (an absent key counts too), not a count of keys that existed.
   */
  delete(keyOrKeys: string | string[]): Promise<{ deleted: number }>;
  /**
   * Server-side copy within the app's silo (requires `storage.read` **and**
   * `storage.write`: it reads the source and writes the destination).
   */
  copy(
    fromKey: string,
    toPathname: string,
    opts?: { allowOverwrite?: boolean }
  ): Promise<StoragePutResult>;
}

// ── ctx ───────────────────────────────────────────────────────────────────────

/** One of the org's locations, as `ctx.org.places()` returns it. */
export interface OxyOrgPlace {
  id: string;
  org_id: string;
  name: string;
  /** The tenant's word for this level — `region`, `store` — or `null`. */
  kind: string | null;
  /** The place this one sits inside, or `null` for a root. */
  parent_id: string | null;
  status: "pre_launch" | "launching" | "open" | "archived" | "terminated";
  /** IANA zone; what "due by close" means here. */
  timezone: string;
  /** The tenant's own id, if any. */
  external_id: string | null;
  /** `system` → id: what Toast, a camera console, payroll call this place. */
  external_ids: Record<string, string>;
  created_at: string;
  updated_at: string;
}

/** One assignment — a person holding a position at a place (or org-wide). */
export interface OxyOrgAssignment {
  id: string;
  user_id: string;
  user_name: string;
  user_kind: "member" | "frontline";
  role_id: string;
  role_name: string;
  /** `location` — held at one place; `franchisor` — held across the org. */
  role_scope: "location" | "franchisor";
  /** `null` for an org-wide position. */
  location_id: string | null;
  location_name: string | null;
  /** Who they report to at that place, if recorded. */
  supervisor_id: string | null;
  supervisor_name: string | null;
  created_at: string;
}

/**
 * One window of activity in {@link OxyPlatformOrg.weekly} or `last7d`. Only
 * production counts, and the `*People` counts leave staff out: staff are the
 * members of the deployment's internal orgs (`OXY_INTERNAL_ORGS`).
 */
export interface OxyPlatformWeek {
  /** Distinct non-staff users with a production app view or a thread. */
  activePeople: number;
  /** Distinct non-staff users with a production app view. */
  appPeople: number;
  /** Production app views, staff included. */
  appViews: number;
  /** Distinct non-staff users who started a thread. */
  chatPeople: number;
  threads: number;
  /** Top-level customer agent runs: no platform daemon, no staff preview or dry run. */
  agentRuns: number;
  agentRunFailures: number;
  /**
   * US dollars of LLM usage by this window's `agentRuns` and every run they
   * delegated to, priced exactly as Admin → Metrics prices it (same token
   * sums, same rate table). The platform's own runs and staff previews and dry
   * runs are left out, as from `agentRuns`, so Admin → Metrics' per-org cost,
   * which prices every run, can read higher. A model with no price adds 0; see
   * `llmUnpricedRuns`. Absent on a server older than the field.
   */
  llmCostUsd?: number;
  /**
   * Runs among those that made LLM calls on a model with no price, so their
   * tokens are not in `llmCostUsd`; non-zero means the cost reads low. A
   * delegated run counts as a run of its own here (as Admin → Metrics counts
   * runs), so this is not a share of `agentRuns`. Absent on a server older
   * than the field.
   */
  llmUnpricedRuns?: number;
  /** Production function invocations. */
  functionCalls: number;
  functionFailures: number;
  /** Promotions to production. */
  releases: number;
}

/** One org on the deployment, as {@link OxyPlatformFacts.orgs} lists it. Ids and counts only. */
export interface OxyPlatformOrg {
  id: string;
  slug: string;
  name: string;
  createdAt: string;
  /** One of the deployment's internal orgs (`OXY_INTERNAL_ORGS`): one of our own. */
  internal: boolean;
  /** The managing partner's org, or `null`. */
  partnerOrgId: string | null;
  /**
   * Every org member, staff who belong to the org included: billing's seat
   * count, not a count of the customer's own people.
   */
  members: number;
  workspaces: number;
  billing: { status: string | null; seatsPaid: number | null; graceEndsAt: string | null };
  /**
   * The latest sign-in among the org's members, staff included. A member
   * provisioned and never signed in reads as their provisioning time.
   */
  lastSignInAt: string | null;
  /**
   * The customer's own latest app view, thread or function call in the last
   * 180 days; never staff's or a schedule's. `null` means no customer activity
   * in the last 180 days.
   */
  lastActivityAt: string | null;
  apps: {
    id: string;
    slug: string;
    name: string;
    publishedAt: string | null;
    /** The app's latest production view by anyone, staff included: its last open. */
    lastActiveAt: string | null;
    /**
     * The latest production view by a non-staff person in the last 180 days:
     * the customer's own last use, which staff opening the app never moves.
     * `null` when no customer opened it in that time. Absent on a server older
     * than the field.
     */
    customerLastActiveAt?: string | null;
    /**
     * Distinct non-staff people with a production view of the app in the
     * rolling seven days `last7d` covers. Absent on a server older than the
     * field.
     */
    people7d?: number;
  }[];
  milestones: {
    firstWorkspaceAt: string | null;
    firstAppPublishedAt: string | null;
    firstThreadAt: string | null;
  };
  /** Aligned with {@link OxyPlatformFacts.weeks}: same length, same order. */
  weekly: OxyPlatformWeek[];
  /** The rolling seven days up to `generatedAt`. */
  last7d: OxyPlatformWeek;
}

/** What `ctx.platform.facts()` resolves to. */
export interface OxyPlatformFacts {
  /** ISO timestamp of the build; a reply may be up to five minutes old. */
  generatedAt: string;
  /** The Monday (UTC, `YYYY-MM-DD`) of each completed ISO week, oldest first. */
  weeks: string[];
  /** Every org on the deployment, sorted by name. */
  orgs: OxyPlatformOrg[];
}

/**
 * `ctx.platform` — reads about the platform itself, for an internal app.
 *
 * Two gates, both fail closed. The function's manifest entry must declare
 * `"platform": { "facts": true }`, or the call throws with
 * `PlatformCapabilityMissing` in its message; and the app's org must be one of
 * the deployment's internal orgs (`OXY_INTERNAL_ORGS`), or it throws with
 * `PlatformFactsNotEnabled`. A failed read throws `PlatformFactsUnavailable`,
 * and a `weeks` that is not a number `PlatformFactsBadRequest`.
 */
/** One kiosk device, as `ctx.oxygen.frontline.devices.list()` answers it. */
export interface OxyKioskDevice {
  id: string;
  name: string;
  return_to: string | null;
  created_at: string;
  bound_at: string | null;
  last_seen_at: string | null;
  revoked_at: string | null;
  /** Set while an enrol link is outstanding; the link itself is not recoverable. */
  enrol_expires_at: string | null;
  location_id: string | null;
  location_name: string | null;
  idle_timeout_seconds: number;
}

/** A device's one-time enrol link: what `create` and `reissueLink` answer. */
export interface OxyKioskEnrolLink {
  id: string;
  name: string;
  /** Open it on the tablet to bind it. A secret for as long as it lives. */
  enrol_url: string;
  bind_path: string;
  expires_at: string;
}

/** What `ctx.oxygen.frontline.devices.create` takes. */
export interface OxyKioskDeviceCreate {
  name: string;
  /** One of the org's location ids: the store the tablet sits at. */
  locationId?: string | null;
  /** Where the tablet lands after a PIN; held to the platform's allowlist. */
  returnTo?: string | null;
  idleTimeoutSeconds?: number | null;
}

/**
 * `ctx.oxygen` — what this app may do in Oxygen itself, as the app, once an
 * org admin approved it. Three gates, all fail closed: the function's manifest
 * entry asks (`"oxygen": { … }`, else `OxygenCapabilityMissing`), an org admin
 * approved the app under App access (else `AppAccessNotApproved`), and the
 * environment is production (else `EnvironmentRefused`). No key and no
 * network: the host does the work in-process. Any trigger may call it: a
 * person, a schedule, a webhook, an event or a manual run; the audit row says
 * which.
 *
 * **Oxygen checks the app, not the person.** Any user this function serves can
 * reach these through it; deciding who may ask is the function's own code.
 */
export interface OxyOxygenApi {
  frontline: OxyFrontlineApi;
  sourceUploads: OxySourceUploadsApi;
}

/** `ctx.oxygen.frontline` — the organization's kiosk devices. */
export interface OxyFrontlineApi {
  devices: {
    list(): Promise<{ devices: OxyKioskDevice[] }>;
    create(input: OxyKioskDeviceCreate): Promise<OxyKioskEnrolLink>;
    /** A new link for a device that has not bound; the previous link dies. */
    reissueLink(id: string): Promise<OxyKioskEnrolLink>;
    /** `revoked` is false for a device that was already revoked. */
    revoke(id: string): Promise<{ revoked: boolean; id: string }>;
  };
}

/** What `ctx.oxygen.sourceUploads.report` takes. */
export interface OxySourceReport {
  /** The report's bytes, base64-encoded (`ctx.fetch(…, { encoding: "base64" })` gives this). */
  file: string;
  /** Its name; the period is read from it when none is given. `.csv` only. */
  fileName: string;
  /**
   * The pipeline whose landing zone it goes to, by name: one the function's
   * `oxygen.sourceUploads.pipelines` lists and an org admin approved.
   */
  pipeline: string;
  /** Names the object: re-sending one id for one period replaces it. */
  workflowId: string;
  /** Both or neither. */
  reportYear?: number;
  reportMonth?: number;
}

/** Where the report landed, and what the loader will make of it. */
export interface OxyUploadedReport {
  location: string;
  report_year: number;
  report_month: number;
  rows: number;
}

/**
 * `ctx.oxygen.sourceUploads` — a pipeline's landing zone. The gates of
 * {@link OxyOxygenApi}, with `"oxygen": { "sourceUploads": … }`.
 */
export interface OxySourceUploadsApi {
  report(input: OxySourceReport): Promise<OxyUploadedReport>;
}

export interface OxyPlatformApi {
  /**
   * Ids and counts about every org on the deployment, never an email, a
   * message or a row of customer data. `weeks` is held to 1..26 (default 8).
   */
  facts(opts?: { weeks?: number }): Promise<OxyPlatformFacts>;
}

/** What `ctx.llm.complete` takes. */
export interface LlmCompleteRequest {
  /** A model name from the workspace's config.yml. Omit for its default model. */
  model?: string;
  system?: string;
  /** At most 10 `document` and `image` blocks in all; the text blocks are joined with a blank line. */
  content: LlmContentBlock[];
  /**
   * A JSON Schema. The answer is JSON matching it, parsed into `json`. To work on every model,
   * list every property in `required` (an optional one typed nullable) and leave
   * `additionalProperties` out or `false`: OpenAI's own API refuses anything else before the call.
   */
  schema?: Record<string, unknown>;
  /** Default 4096, at most 32000. */
  maxTokens?: number;
}

/** The tokens one `ctx.llm.complete` call used. Anthropic models cache the `system` prompt
 * for 5 minutes (`cacheWriteTokens` on first send, `cacheReadTokens` after); `content` is never cached. */
export interface LlmUsage {
  inputTokens: number;
  outputTokens: number;
  cacheReadTokens: number;
  cacheWriteTokens: number;
}

/** What `ctx.llm.complete` resolves to. */
export interface LlmCompleteResult<T = unknown> {
  text: string;
  /** Set when `schema` was given and `text` parsed as JSON. Absent when the answer was cut short: read `stopReason`. */
  json?: T;
  model: string;
  stopReason: "end_turn" | "max_tokens" | "tool_use" | "pause_turn";
  usage: LlmUsage;
}

/**
 * `ctx.llm` — one model call on the workspace's own model, made by the host.
 * No key reaches the function.
 *
 * Two gates, both fail closed. The function's manifest entry must declare
 * `"llm": { "enabled": true }`, or the call throws with `LlmCapabilityMissing`
 * in its message; and one invocation may make at most 20 calls, after which the
 * call throws `LlmCallLimit`. A request the host cannot use throws
 * `LlmBadRequest`, a model the workspace lacks `LlmModelNotFound`, a model the
 * platform could not reach `LlmUnavailable` (retry), a failed call
 * `LlmFailed` with the failure class and never the provider's words, a
 * `document` or `image` block without `storage.read` `StorageCapabilityMissing`, a model that
 * reads no PDFs (or no pictures) `LlmAttachmentNotSupported`, and a call while an Oxygen operator has stopped the org's model calls
 * `LlmSuspended` (retry later).
 * A server older than December 2026 does not bind `ctx.llm`.
 */
export interface OxyLlmApi {
  complete<T = unknown>(request: LlmCompleteRequest): Promise<LlmCompleteResult<T>>;
}

/** `ctx.app`: the build an invocation runs and its environment. Read-only. */
export interface OxyFunctionApp {
  /** The `app_builds` id (a UUID) of the build this invocation runs. */
  readonly buildId: string;
  /** Same value as `ctx.environment`: `"production"` or `"staging"`. */
  readonly environment: string;
}

/**
 * The data-plane context passed as the second argument to a function's default
 * export. Mirrors the host-assembled `ctx` (`__buildCtx` in `runtime.rs`);
 * every member is a host-provided async function bridged to a Rust backend,
 * except `crypto`, which is synchronous (pure CPU inside the isolate).
 */
export interface OxyFunctionContext extends OxyFunctionTaskMembers {
  /** Invoking user (route) or system identity (schedule/airway). */
  user: OxyFunctionUser;
  /**
   * The org's people directory. Requires `"org": { "read": true }` in this
   * function's manifest entry — without it the call is rejected before any
   * query reaches the database.
   *
   * For naming a person: an assignee, a roster entry, who submitted something.
   * Returns a display name and a role, and deliberately **no email, no phone,
   * no location**.
   *
   * Who is in it: **people who can reach this app**. Org members, plus frontline
   * workers holding a grant on this app — `kind` tells them apart, so a caller
   * that must not name a worker can refuse on the field rather than by
   * convention. A worker's `role` is `null`: that vocabulary is org membership's
   * and a worker has none.
   *
   * REQUIRED, like every sibling here — `oltp`, `secrets`, `email`, `storage`,
   * `airway` are all gated and all declared required. The binding is
   * unconditional: `__buildCtx` is a static string that attaches `org` whatever
   * the manifest says, and the refusal lives in the op, not in the binding. An
   * optional member would therefore be a lie in the other direction, and under
   * `strict` it makes `ctx.org.people()` — the spelling in every doc here and
   * the only one the host binds — fail with "possibly undefined".
   */
  org: {
    people(): Promise<{
      people: Array<{
        id: string;
        name: string;
        /** The org role, or `null` for a frontline worker. */
        role: string | null;
        kind: "member" | "frontline";
      }>;
      total: number;
    }>;
    /**
     * The org's places — every location, with its hierarchy (`parent_id`,
     * the tenant-named `kind`), lifecycle `status`, `timezone`, and what each
     * integration calls it (`external_ids`, e.g. `{ toast: "…" }`). The whole
     * registry, not a reach-scoped slice: an app that shows "Clovis" needs
     * the row before it knows whether the caller reaches it. Same `org.read`
     * capability as `people()`.
     *
     * On a device's call (`ctx.user.kind === "device"`): only the device's own
     * place and its ancestors; refused for a device with no location.
     */
    places(): Promise<{ places: OxyOrgPlace[]; total: number }>;
    /**
     * Who holds which position where — the roster, read. Scoped like
     * `people()`: the assignments of people who can reach this app. Same
     * `org.read` capability. Rosters are edited in Settings, not from a
     * function.
     *
     * On a device's call: the assignments at the device's location, plus the
     * org-wide ones of the people who also hold one there; a supervisor not
     * rostered there is withheld (`null`). Refused for a device with no
     * location.
     */
    assignments(): Promise<{ assignments: OxyOrgAssignment[]; total: number }>;
  };
  /**
   * Ids and counts about every org, for an internal app. See
   * {@link OxyPlatformApi}.
   *
   * Optional, unlike `org`: a server older than October 2026 does not bind it,
   * so `ctx.platform.facts()` there throws a `TypeError` rather than a host
   * refusal. Use `ctx.platform?.facts()` and treat `undefined` as "not on
   * this deployment", as you would `PlatformFactsNotEnabled`. On a current
   * server the binding is always there, whatever the manifest says, and the
   * gates are in the host.
   */
  platform?: OxyPlatformApi;
  /**
   * One model call on the workspace's own model. See {@link OxyLlmApi}.
   *
   * Always bound on a current server, whatever the manifest says: the gates
   * are in the host.
   */
  llm: OxyLlmApi;
  /**
   * Decision runs of this app. See {@link OxyMathApi}.
   *
   * Optional for the reason `platform` is: a server older than November 2026
   * does not bind it. Use `ctx.math?.optimize(...)` where that matters.
   */
  math?: OxyMathApi;
  /**
   * The platform actions an org admin approved for this app. See
   * {@link OxyOxygenApi}.
   *
   * Optional, as `platform`: a server older than November 2026 does not bind
   * it. Use `ctx.oxygen?.frontline.devices` and treat `undefined` as "not on
   * this deployment".
   */
  oxygen?: OxyOxygenApi;
  mail?: import("./mail").OxyMailContext; // the app's own address; absent with no mail domain
  /**
   * Read-only view of the app's configured secrets (project-scoped). Outside
   * production it holds the environment's own values, plus production's for
   * a key that both this build and production's build mark `"shared": true`
   * and that the environment has no value of; any other key with no
   * environment value is unset.
   */
  env: Record<string, string>;
  /**
   * The app environment this invocation runs in: `"production"`, or
   * `"staging"` — an Oxy staff call on the app's staging host, which runs the
   * staging build against production data. Outside production a write with an
   * isolated home lands there: `ctx.storage` works in the environment's own
   * silo (reads fall back to production's same key, read-only),
   * `ctx.email.send` reaches the invoking user alone with the subject prefixed
   * `[staging]`, and `ctx.secrets.set` / `ctx.env` use the environment's own
   * secrets (production's only for keys both builds mark `"shared": true`). Every other
   * write is **held** (`HeldInStaging`; a mutating `ctx.fetch` answers 409 —
   * except a `PUT` to an upload URL the same invocation's
   * `ctx.storage.getUploadUrl` minted, which lands in the environment's silo).
   * Read it to choose a third-party sandbox.
   */
  channel: string;
  /** Alias of {@link channel}: the environments design's name for it. */
  environment: string;
  /**
   * Which published build is answering, and in which environment — the same
   * shape the browser shell injects as `window.__OXY_APP__`, so a record a
   * function writes and one the page writes about the same build carry the
   * same `buildId`. Fixed when the invocation starts and frozen.
   *
   * Optional, like `platform`: a server older than November 2026 does not
   * bind it. Read `ctx.app?.buildId` and treat `undefined` as "unknown build".
   */
  app?: OxyFunctionApp;
  /** Structured per-invocation logging (captured + surfaced with the response). */
  log(...args: unknown[]): void;
  /**
   * HMAC sign / verify and a constant-time compare. Synchronous — no `await`.
   * See {@link OxyCryptoApi}.
   */
  crypto: OxyCryptoApi;
  /**
   * Read-only SQL (`SELECT` / `WITH` only) against the app's default database,
   * capped at the function row limit. Resolves to `{ rows, truncated }` — the
   * shape the host sends (`host.rs` `query`), the same as `ctx.warehouse.query`;
   * `truncated` says the cap cut rows. Destructure it:
   * `const { rows } = await ctx.query(sql)`.
   */
  query(sql: string): Promise<{ rows: OxyFunctionRow[]; truncated: boolean }>;
  /** Read-only SQL with a higher row cap, yielded to the caller in batches. */
  queryStream(
    sql: string,
    opts?: { batchSize?: number }
  ): AsyncGenerator<OxyFunctionRow[], void, unknown>;
  /**
   * SSRF-allowlisted outbound HTTP with a response-size cap. Pass
   * `{ encoding: "base64" }` for a binary response — the default UTF-8 decode
   * corrupts it. Resolves to `{ status, headers, body, encoding }`; see
   * {@link OxyFetchResult.headers} for which headers come back.
   */
  fetch(url: string, init?: OxyFetchInit): Promise<OxyFetchResult>;
  /**
   * Wait `ms` milliseconds. The function isolate has no `setTimeout`; this is
   * its timer. It never waits less than asked: a wait that would end within
   * 250 ms of the run's deadline, or is longer than the function's timeout,
   * throws instead. `ms` must be a finite number, 0 or more. A cancelled run
   * ends a pending sleep at once. The wait counts toward the timeout, not
   * the CPU-time limit, and needs no capability.
   *
   * Optional for an older server, which has no binding: there `ctx.sleep` is
   * `undefined`. On a current server it is always there.
   */
  sleep?(ms: number): Promise<void>;
  warehouse: OxyWarehouseApi;
  /**
   * Run several statements atomically on one connection: commits when your
   * callback resolves, rolls back when it throws, and rethrows your error
   * either way. Resolves to whatever the callback returns.
   *
   * `database` must be in this function's manifest `destinations` — a
   * transaction is a write, and the same fail-closed allowlist applies. Postgres
   * only; other backends reject `ctx.tx` rather than faking it. A customer
   * warehouse is refused unless named in `customerWarehouseWrites`; for the app's
   * own OLTP store use `ctx.oltp.tx`, which needs no destination. A transaction
   * counts as a write even when your callback only reads — `begin` cannot know —
   * so for reads alone use `ctx.warehouse.query`.
   *
   * **Do not catch a failed statement and return normally.** A statement the
   * server rejects aborts the whole transaction, and `COMMIT` on an aborted
   * transaction does not fail — Postgres applies nothing and reports success —
   * so `ctx.tx` refuses to commit and throws instead, naming the statement that
   * poisoned it. Let the error propagate.
   *
   * ```ts
   * const orderId = await ctx.tx("appdb", async (tx) => {
   *   const [{ id }] = await tx.query(
   *     "INSERT INTO orders (table_no) VALUES ($1) RETURNING id",
   *     [tableNo],
   *   );
   *   for (const it of items) {
   *     await tx.exec(
   *       "INSERT INTO order_items (order_id, sku, qty) VALUES ($1, $2, $3)",
   *       [id, it.sku, it.qty],
   *     );
   *   }
   *   return id;
   * });
   * ```
   */
  tx<T>(database: string, fn: (tx: OxyTransaction) => Promise<T> | T): Promise<T>;
  /**
   * **Records your app edits.** Read/write the app's OWN per-org OLTP schema
   * (derived from its slug), with `ctx.oltp.tx` for several statements at once.
   * Gated by the fail-closed `oltp` manifest capability (`{ enabled: true }`).
   * See {@link OxyOltpApi}.
   */
  oltp: OxyOltpApi;
  /**
   * **Facts: what happened.** Append-only history in the app's own Airhouse
   * schema, written as the app. Gated by the fail-closed `airhouse` manifest
   * capability (`{ enabled: true }`). See {@link OxyAirhouseApi}.
   */
  airhouse: OxyAirhouseApi;
  /** Credentials the app rotates — not a state store. See {@link OxySecretsApi}. */
  secrets: OxySecretsApi;
  semantic: OxySemanticApi;
  airway: OxyAirwayApi;
  email: OxyEmailApi;
  /**
   * Tell people in this org something: by user, role at a location, or team.
   * Always lands in their Oxygen inbox; pushed to their devices, emailed
   * (`email`) and DMed on Slack (`slack`) where they can be reached and have
   * not muted the kind. Gated by the fail-closed `notify` capability, with
   * each `kind` declared. Delivery is queued: the call returns once the inbox
   * rows are written. See {@link NotifyInput}.
   */
  notify(input: NotifyInput): Promise<NotifyResult>;
  /** **Files: bytes.** The app's private storage silo. See {@link OxyStorageApi}. */
  storage: OxyStorageApi;
  /** **Events.** Publish an app event. Gated by the `events` capability. See {@link OxyEventsApi}. */
  events: OxyEventsApi;
  /** **Table changes.** Read the rows a table event changed. See {@link OxyTablesApi}. */
  tables: OxyTablesApi;
  /** Delivery facts; set only when this run handles an event. */
  delivery?: OxyDeliveryInfo;
  /**
   * **App calls.** Call or message a `callable` function of another app. Gated
   * by the top-level `calls` in `oxy-app.json`. See {@link OxyAppsApi}.
   */
  apps: OxyAppsApi;
  /**
   * `null` unless another app's `ctx.apps.call` / `send` started this
   * invocation. A `call` or a delivered `send` made by a person runs as that
   * person (`ctx.user` is them, after the platform checked they may open the
   * target app; for a `send`, again at delivery, with the credential they sent
   * it with still valid). One from a background run runs as the system
   * identity. `caller` is for attribution only: `actor` is the person behind
   * the call or send, and `null` when no person was.
   */
  caller: OxyCallerInfo | null;
}

/** Signature of a function's default export: `export default async (req, ctx) => Response`. */
export type OxyFunctionHandler = (
  req: OxyFunctionRequest,
  ctx: OxyFunctionContext
) => Promise<Response> | Response;

export type { LlmContentBlock, LlmDocumentBlock, LlmImageBlock, LlmTextBlock } from "./llm-blocks";
