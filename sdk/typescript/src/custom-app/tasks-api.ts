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
 * 86,400 (`TaskBadRequest` otherwise); 8 enqueues per invocation
 * (`TaskEnqueueLimit`); 16 live tasks per app and environment
 * (`TaskQueueFull`; a held key still joins). A read-only function cannot
 * enqueue. `TaskUnavailable` is the platform's failure: retry.
 *
 * Every task a task's run queues, whatever function it names, waits at least
 * 5 seconds: a smaller `delaySeconds` is raised to 5, not refused (a task that
 * queues itself, or two that queue each other, with no delay is a busy loop).
 * The answer's `delaySeconds` is the delay the enqueue used; on
 * `deduped: true` the live task keeps its own start.
 * A server older than December 2026 does not bind `ctx.tasks`.
 */
export interface OxyTasksApi extends Partial<OxyTaskHoldApi> {
  enqueue(
    fn: string,
    opts: { key: string; delaySeconds?: number; ref?: string }
  ): Promise<OxyTaskEnqueued>;
}

/**
 * `ctx.tasks.hold / release / held`: hold this app environment's queued work,
 * without losing it. While held, no queued run of the environment starts:
 * tasks, cron fires, Run now and event deliveries wait, queued and untouched,
 * and spend no attempt. Runs already running finish. A route call is not
 * queued, so it is never held: a drain function a person runs through its
 * route should check `held()` itself. Releasing starts the backlog within a
 * few seconds. A cron that fires while held leaves one run waiting, not one
 * per fire.
 *
 * The hold is always on the calling run's own app environment: a sandbox
 * holds only itself. A read-only function cannot `hold` or `release`.
 *
 * Optional on {@link OxyTasksApi}: a server older than this SDK's release
 * binds `enqueue` only.
 */
export interface OxyTaskHoldApi {
  /**
   * Hold the environment. `reason` is a short label (at most 200 characters)
   * shown to the app's admins and staff, not data. `forSeconds` (60 to
   * 604,800, a minute to a week) lifts it by itself; without it the hold
   * lasts until `release()`. A hold while held renews it: the new reason and
   * end replace the old, and `since` is kept. `TaskBadRequest` for arguments
   * out of range; `TaskUnavailable` is the platform's failure: retry.
   */
  hold(opts?: { reason?: string; forSeconds?: number }): Promise<OxyTaskHold>;
  /** Lift the hold. `released` is whether one was in force. */
  release(): Promise<{ released: boolean }>;
  /** The hold in force, or `{ held: false }`. */
  held(): Promise<OxyTaskHold | { held: false }>;
}

/** A hold in force, as `ctx.tasks.hold` and `ctx.tasks.held` answer it. */
export interface OxyTaskHold {
  held: true;
  /** The label it was held with; `""` when none was given. */
  reason: string;
  /** When the hold began, RFC 3339. */
  since: string;
  /** When it lifts by itself, RFC 3339; absent for a hold until released. */
  until?: string;
}

/** What `ctx.tasks.enqueue` answers. */
export interface OxyTaskEnqueued {
  /** The task queued, or the live one with the same key that absorbed the enqueue. */
  taskId: string;
  /** `true` when a live task with the same key absorbed the enqueue. */
  deduped: boolean;
  /**
   * The delay the enqueue used, in seconds: the one asked, or 5 when a task's
   * run asked for less. Optional: a server before this field does not send it.
   */
  delaySeconds?: number;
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
