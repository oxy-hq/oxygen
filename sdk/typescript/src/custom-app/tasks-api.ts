// `ctx.tasks` and `ctx.task`, out of `function-context.ts`: a function queueing
// a run of one of its own app's functions, and what a run so queued reads.

/**
 * `ctx.tasks`: queue a run of one of **this app's** functions, in this run's
 * environment. A task is a wake-up, not a message: it carries a `key` and an
 * optional `ref` (an id, at most 200 characters), never a body. Keep the data
 * in the app's own store and read it in the task.
 *
 * The target must declare `"task": true` in its `oxy-app.json` entry, in the
 * build this environment serves; otherwise the call throws `TaskRefused`. A
 * live task (queued or running) with the same `key` absorbs the enqueue: the
 * answer is its `taskId` and `deduped: true`. The task's run is the system's,
 * retried by the target's `retries`; it reads `ctx.task`.
 *
 * Limits: `key` 1 to 200 characters, `delaySeconds` a whole number from 0 to
 * 86,400 (`TaskBadRequest` otherwise); 20 enqueues per invocation
 * (`TaskEnqueueLimit`); 200 live tasks per app and environment
 * (`TaskQueueFull`; a held key still joins). A read-only function cannot
 * enqueue. `TaskUnavailable` is the platform's failure: retry.
 * A server older than December 2026 does not bind `ctx.tasks`.
 */
export interface OxyTasksApi {
  enqueue(
    fn: string,
    opts: { key: string; delaySeconds?: number; ref?: string }
  ): Promise<{ taskId: string; deduped: boolean }>;
}

/** `ctx.task`: what started this run, when the app's own `ctx.tasks.enqueue` did. */
export interface OxyTaskInfo {
  /** The key it was queued with. */
  readonly key: string;
  /** The `ref` it was queued with, or absent. */
  readonly ref?: string;
  /** Which run of the task this is, from 1: a retry or a re-run after a lost worker adds one. */
  readonly attempt: number;
  /** The function and invocation that queued it. */
  readonly enqueuedBy: { readonly function: string; readonly invocationId: string };
}

/** The task members of `OxyFunctionContext`, which extends this. */
export interface OxyFunctionTaskMembers {
  /**
   * Queue a run of one of this app's own functions. See {@link OxyTasksApi}.
   *
   * Optional for the reason `platform` is: a server older than December 2026
   * does not bind it.
   */
  tasks?: OxyTasksApi;
  /**
   * Set only on a run the app's own `ctx.tasks.enqueue` queued: its key, ref,
   * attempt and who queued it. See {@link OxyTaskInfo}.
   */
  task?: OxyTaskInfo;
}
