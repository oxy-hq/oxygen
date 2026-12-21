// `createTestContext({ task })` — `ctx.tasks` and `ctx.task` in a test.
//
// An enqueue is recorded in `state.tasks.queued`, never run. It is checked as
// the host checks it (`host/tasks_op.rs`): the per-invocation cap, the
// arguments, then the target — a function of this manifest that declares
// `"task": true`. A queued task with the same function and key absorbs the
// enqueue (`deduped: true`), as a live one does on the queue; remove it from
// `queued` to model its run finishing. Past the live cap, `TaskQueueFull`. In
// a task's run (`createTestContext({ task })`), every enqueue waits at least
// `TASK_LIMITS.taskRunDelaySeconds`, as on the host.
//
// `hold / release / held` (`host/tasks_hold_op.rs`) keep the environment's
// hold in `state.tasks.hold`, checked as the host checks it. A test context
// runs nothing queued, so a hold changes nothing else here: assert on
// `state.tasks.hold`, or set it before the run to see a function read
// `held()`.

import type {
  OxyTaskEnqueued,
  OxyTaskHold,
  OxyTaskHoldApi,
  OxyTaskInfo,
  OxyTasksApi
} from "../custom-app/tasks-api";
import type { HostOpImpl } from "./context";
import type { ManifestLike } from "./gates";
import { type HostOp, REFUSALS, SURFACES, TASK_LIMITS } from "./host-contract";
import { refuse, render } from "./host-error";

/** One task a test context queued. */
export interface QueuedTask {
  taskId: string;
  function: string;
  key: string;
  ref: string | null;
  delaySeconds: number;
}

export interface TestTasks {
  /**
   * The live tasks, in the order they were queued. A test may remove one to
   * model its run finishing, which frees its key and its place under the cap.
   */
  readonly queued: QueuedTask[];
  /**
   * The environment's hold in force, as `ctx.tasks.held()` answers it, or
   * `null`. A test may set it to model a hold placed elsewhere (by an admin,
   * or by another run).
   */
  hold: OxyTaskHold | null;
}

/** Ids handed out per store, so a removed task's id is never reused. */
const issued = new WeakMap<TestTasks, number>();

export function createTestTasks(): TestTasks {
  const tasks: TestTasks = { queued: [], hold: null };
  issued.set(tasks, 0);
  return tasks;
}

/** `ctx.task` as a test hands it: a copy, frozen like the runtime's. */
export function taskFrom(task: OxyTaskInfo | null | undefined): OxyTaskInfo | undefined {
  if (!task) return undefined;
  return Object.freeze({ ...task, enqueuedBy: Object.freeze({ ...task.enqueuedBy }) });
}

function bad(
  template: { source: string; refusal: string },
  vars: Record<string, string | number> = {}
) {
  return refuse(SURFACES.tasks, REFUSALS.taskBadRequest, { why: render(template, vars) });
}

function refused(
  template: { source: string; refusal: string },
  vars: Record<string, string | number>
) {
  return refuse(SURFACES.tasks, REFUSALS.taskRefused, { why: render(template, vars) });
}

/** Unicode code points, as the host's `chars().count()` counts them. */
function codePoints(text: string): number {
  let n = 0;
  for (const _ of text) n++;
  return n;
}

/** `key`: a non-empty string of at most `TASK_LIMITS.keyChars` code points. */
function readKey(key: unknown): string {
  if (typeof key !== "string" || key === "") throw bad(REFUSALS.taskKeyRequired);
  const keyChars = codePoints(key);
  if (keyChars > TASK_LIMITS.keyChars) {
    throw bad(REFUSALS.taskKeyLength, {
      chars: keyChars,
      MAX_TASK_KEY_CHARS: TASK_LIMITS.keyChars
    });
  }
  return key;
}

/** `ref`: absent (null) or a string of at most `TASK_LIMITS.refChars` code points. */
function readRef(raw: unknown): string | null {
  const ref = raw === undefined || raw === null ? null : raw;
  if (ref !== null && typeof ref !== "string") {
    throw bad(REFUSALS.taskMemberType, { key: "ref" });
  }
  const refChars = ref === null ? 0 : codePoints(ref);
  if (refChars > TASK_LIMITS.refChars) {
    throw bad(REFUSALS.taskRefLength, {
      chars: refChars,
      MAX_TASK_REF_CHARS: TASK_LIMITS.refChars
    });
  }
  return ref;
}

/** `delaySeconds`: a whole number from 0 to `TASK_LIMITS.delaySeconds`, 0 when absent. */
function readDelay(raw: unknown): number {
  const delay = raw ?? 0;
  if (
    typeof delay !== "number" ||
    !Number.isInteger(delay) ||
    delay < 0 ||
    delay > TASK_LIMITS.delaySeconds
  ) {
    throw bad(REFUSALS.taskDelay, { MAX_TASK_DELAY_SECS: TASK_LIMITS.delaySeconds });
  }
  return delay;
}

/** The checked arguments of one enqueue, or the host's refusal. */
function readRequest(a: Record<string, unknown>): Omit<QueuedTask, "taskId"> {
  const fn = a.function;
  if (typeof fn !== "string" || fn.trim() === "") throw bad(REFUSALS.taskFunctionMissing);
  const key = readKey(a.key);
  const ref = readRef(a.ref);
  const delaySeconds = readDelay(a.delaySeconds);
  return { function: fn, key, ref, delaySeconds };
}

/** The run that enqueues: its `ctx.environment`, and `ctx.task` when a task started it. */
export interface TaskRun {
  environment: string;
  task?: OxyTaskInfo;
}

/**
 * The `tasks.enqueue` op body. `count` is this invocation's enqueues so far,
 * including this one.
 */
export function enqueueTask(
  tasks: TestTasks,
  manifest: ManifestLike,
  run: TaskRun,
  count: number,
  a: Record<string, unknown>
): Required<OxyTaskEnqueued> {
  const { environment } = run;
  if (count > TASK_LIMITS.perInvocation) {
    throw refuse(SURFACES.tasks, REFUSALS.taskEnqueueLimit, {
      MAX_TASK_ENQUEUES_PER_INVOCATION: TASK_LIMITS.perInvocation
    });
  }
  const request = readRequest(a);
  if (run.task) {
    request.delaySeconds = Math.max(request.delaySeconds, TASK_LIMITS.taskRunDelaySeconds);
  }
  const { delaySeconds } = request;
  const entry = manifest.functions?.[request.function];
  if (!entry) {
    throw refused(REFUSALS.taskNoFunction, { name: request.function, environment });
  }
  if (entry.task !== true) {
    throw refused(REFUSALS.taskNotMarked, { name: request.function, environment });
  }
  const live = tasks.queued.find((t) => t.function === request.function && t.key === request.key);
  if (live) return { taskId: live.taskId, deduped: true, delaySeconds };
  if (tasks.queued.length >= TASK_LIMITS.live) {
    throw refuse(SURFACES.tasks, REFUSALS.taskQueueFull, {
      MAX_LIVE_TASKS: TASK_LIMITS.live,
      environment
    });
  }
  const n = (issued.get(tasks) ?? 0) + 1;
  issued.set(tasks, n);
  const taskId = `task-${n}`;
  tasks.queued.push({ taskId, ...request });
  return { taskId, deduped: false, delaySeconds };
}

function holdBad(
  template: { source: string; refusal: string },
  vars: Record<string, string | number> = {}
) {
  return refuse(SURFACES.tasksHold, REFUSALS.taskBadRequest, { why: render(template, vars) });
}

/** `hold`'s `{ reason?, forSeconds? }`, checked as the host checks it. */
function readHold(a: Record<string, unknown>): { reason: string; forSeconds: number | null } {
  const raw = a.reason ?? null;
  if (raw !== null && typeof raw !== "string") throw holdBad(REFUSALS.holdReasonType);
  const reason = raw === null ? "" : raw.trim();
  const chars = codePoints(reason);
  if (chars > TASK_LIMITS.holdReasonChars) {
    throw holdBad(REFUSALS.holdReasonLength, {
      chars,
      MAX_HOLD_REASON_CHARS: TASK_LIMITS.holdReasonChars
    });
  }
  const secs = a.forSeconds ?? null;
  if (
    secs !== null &&
    (typeof secs !== "number" ||
      !Number.isInteger(secs) ||
      secs < TASK_LIMITS.minHoldSeconds ||
      secs > TASK_LIMITS.maxHoldSeconds)
  ) {
    throw holdBad(REFUSALS.holdForSeconds, {
      MIN_HOLD_SECS: TASK_LIMITS.minHoldSeconds,
      MAX_HOLD_SECS: TASK_LIMITS.maxHoldSeconds
    });
  }
  return { reason, forSeconds: secs };
}

/** The hold in force: `null` once its `until` has passed. */
function liveHold(tasks: TestTasks, now: number): OxyTaskHold | null {
  const hold = tasks.hold;
  if (hold?.until !== undefined && Date.parse(hold.until) <= now) return null;
  return hold;
}

/** The `tasks.hold` op body: a new hold, or the one in force renewed with its `since` kept. */
export function holdTasks(tasks: TestTasks, a: Record<string, unknown>): OxyTaskHold {
  const { reason, forSeconds } = readHold(a);
  const now = Date.now();
  const since = liveHold(tasks, now)?.since ?? new Date(now).toISOString();
  const hold: OxyTaskHold = { held: true, reason, since };
  if (forSeconds !== null) hold.until = new Date(now + forSeconds * 1000).toISOString();
  tasks.hold = hold;
  return { ...hold };
}

/** The `tasks.release` op body. */
export function releaseTasks(tasks: TestTasks): { released: boolean } {
  const released = liveHold(tasks, Date.now()) !== null;
  tasks.hold = null;
  return { released };
}

/** The `tasks.held` op body. */
export function heldTasks(tasks: TestTasks): OxyTaskHold | { held: false } {
  const hold = liveHold(tasks, Date.now());
  return hold ? { ...hold } : { held: false };
}

export interface TasksDeps {
  op: (name: HostOp, args: Record<string, unknown>, impl: HostOpImpl) => Promise<unknown>;
  tasks: TestTasks;
  manifest: ManifestLike;
  /** The context's `environment` and `task`, read at each enqueue. */
  run: () => TaskRun;
}

/** `ctx.tasks` for one test context, counting its enqueues for the per-invocation cap. */
export function fakeTasks(deps: TasksDeps): OxyTasksApi & OxyTaskHoldApi {
  let enqueues = 0;
  return {
    hold: (opts) =>
      deps.op("tasks.hold", { reason: opts?.reason, forSeconds: opts?.forSeconds }, (a) =>
        holdTasks(deps.tasks, a)
      ) as Promise<OxyTaskHold>,
    release: () =>
      deps.op("tasks.release", {}, () => releaseTasks(deps.tasks)) as Promise<{
        released: boolean;
      }>,
    held: () =>
      deps.op("tasks.held", {}, () => heldTasks(deps.tasks)) as Promise<
        OxyTaskHold | { held: false }
      >,
    enqueue: (fn, opts) =>
      deps.op(
        "tasks.enqueue",
        { function: fn, key: opts?.key, delaySeconds: opts?.delaySeconds, ref: opts?.ref },
        (a) => {
          enqueues += 1;
          return enqueueTask(deps.tasks, deps.manifest, deps.run(), enqueues, a);
        }
      ) as Promise<OxyTaskEnqueued>
  };
}
