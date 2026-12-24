// `ctx.apps` and `ctx.caller`: one app's function calling another's, and the files that go with
// the call. Types only; the errors are `@oxy-hq/sdk/apps`.

/** `ctx.apps` — call or message a `callable` function of another app. */
export interface OxyAppsApi {
  /**
   * Call `fn` of app `app` and wait for its JSON answer. The pair must be
   * listed in `oxy-app.json`'s top-level `calls`. Runs the target's build in
   * this environment (production calls production, staging calls staging, a
   * sandbox the target's same sandbox). Throws `AppCallError`
   * (`@oxy-hq/sdk/apps`) on failure. `timeoutMs` caps the wait; the callee's
   * budget is the smaller of it, the callee function's own timeout and this
   * invocation's remaining time.
   *
   * `files` are keys of this app's `ctx.storage`, each copied into the other
   * app's storage before its function runs; it finds the copies in
   * `ctx.caller.files`. This function needs `storage.read`, and so does the one
   * called. At most 20 files and 50 MiB together. Any key that is missing, or
   * not this app's, refuses the call (`refused`) with nothing copied.
   */
  call<T = unknown>(
    app: string,
    fn: string,
    body?: unknown,
    opts?: { timeoutMs?: number; files?: string[] }
  ): Promise<T>;
  /**
   * Fire and forget: queue a call to `fn` of `app` and return at once.
   * `key` makes a repeated send the same one; `delaySeconds` holds it back.
   *
   * `files` go as they do with {@link OxyAppsApi.call}, copied now: the source
   * may be deleted before the delivery. A repeat with the same `key` and files
   * makes no second copy; with other files it is refused.
   */
  send(
    app: string,
    fn: string,
    body?: unknown,
    opts?: { delaySeconds?: number; key?: string; files?: string[] }
  ): Promise<{ eventId: string }>;
}

/**
 * A file another app sent with its call: a copy in THIS app's storage, under
 * `from/<calling app>/`, which this app reads, keeps and deletes as its own
 * (a `storage.retention` rule for `from/` expires them).
 */
export interface OxyHandedFile {
  /** The copy's key, for `ctx.storage.get`, `getDownloadUrl` and the rest. */
  key: string;
  /**
   * The file's original name, e.g. `statement december.pdf`: an email
   * attachment's as the sender named it. A file uploaded from the browser
   * (presigned URL), or stored before names were kept, has the last part of its
   * key.
   */
  name: string;
  /** The type the calling app stored it with. */
  contentType: string;
  /** Its size in bytes. */
  size: number;
}

/** Who started this invocation, on `ctx.caller`, when another app's call or send did. */
export interface OxyCallerInfo {
  /** The calling app's slug. */
  app: string;
  /** The calling function's name. */
  function: string;
  /** The calling invocation's id. */
  invocationId: string;
  /** The caller's verified actor, for attribution only (never authorization). */
  actor: string | null;
  /**
   * The files sent with the call (`{ files }`), in the order they were named.
   * Absent when there were none: a function that needs one should say so.
   */
  files?: OxyHandedFile[];
}
