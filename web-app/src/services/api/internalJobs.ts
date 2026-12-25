import { apiClient } from "./axios";

export interface QueueStatusCounts {
  queued: number;
  claimed: number;
  completed: number;
  failed: number;
  cancelled: number;
  dead: number;
}

export interface QueueStatsResponse {
  last_1h: QueueStatusCounts;
  last_24h: QueueStatusCounts;
  total: QueueStatusCounts;
}

export interface QueueRow {
  task_id: string;
  run_id: string;
  queue_status: string;
  worker_id: string | null;
  claim_count: number;
  max_claims: number;
  last_heartbeat: string | null;
  claimed_at: string | null;
  created_at: string;
  updated_at: string;
  task_type: string | null;
  /** Decoded TaskSpec JSON (agent_id / workflow_ref / question / variables…). */
  spec: unknown;
  // Enriched tenant + run context (LEFT-joined; null for system/orphan jobs).
  workspace_id: string | null;
  workspace_name: string | null;
  org_id: string | null;
  org_name: string | null;
  run_status: string | null;
  run_error_message: string | null;
  originating_user_email: string | null;
}

/** What the worker registry says a worker is doing; `unregistered` predates the registry. */
export type WorkerState = "live" | "lost" | "stopped" | "unregistered";

export interface WorkerDto {
  worker_id: string;
  last_claim_at: string | null;
  inflight_count: number;
  /** Registry fields. Null/absent for a worker that predates the registry. */
  state?: WorkerState;
  role?: string | null;
  host?: string | null;
  version?: string | null;
  commit_sha?: string | null;
  max_inflight?: number | null;
  started_at?: string | null;
  last_seen_at?: string | null;
  stopped_at?: string | null;
}

export interface WorkersResponse {
  supported: boolean;
  workers: WorkerDto[];
}

export interface ScheduledJob {
  name: string;
  interval_secs: number;
  description: string;
  last_known_run_at: string | null;
  trigger_path: string | null;
}

/**
 * One cause of failure: failed and dead jobs of one task type, in one workspace, whose
 * errors match once ids and counts are masked (`GET /admin/internal-jobs/failure-groups`).
 */
export interface FailureGroup {
  task_type: string;
  workspace_id: string | null;
  workspace_name: string | null;
  org_id: string | null;
  org_name: string | null;
  /** The error with ids and counts masked — what the group is keyed on. */
  signature: string;
  /** The newest occurrence's message, unmasked. */
  latest_error: string | null;
  occurrences: number;
  dead: number;
  first_seen: string;
  last_seen: string;
  latest_task_id: string;
}

export interface FailureGroupsResponse {
  days: number;
  groups: FailureGroup[];
}

/** One queue row of the all-tasks list (`GET /tasks`), with its retry and pause context. */
export interface TaskRow extends QueueRow {
  /** The run's kind: "airway", "workflow", "analytics", "app_function", "compile_git", … */
  source_type: string | null;
  /** Earliest claimable time; a retry backoff or a deferral puts it in the future. */
  available_at: string;
  /** Declared retries already spent. */
  retry_attempt: number;
  root_task_id: string;
  parent_task_id: string | null;
  /** Error of the last failed attempt that was retried. */
  last_error: string | null;
  /** Queued, and an active pause is holding its run. */
  paused: boolean;
}

export type TaskEvent =
  | "enqueued"
  | "claimed"
  | "completed"
  | "failed"
  | "cancelled"
  | "dead_lettered"
  | "retry_scheduled"
  | "lost_claim"
  | "released"
  | "deferred"
  | "revived"
  | "requeued"
  | "adopted"
  | "other";

export interface TaskTransition {
  id: number;
  at: string;
  from_status: string | null;
  to_status: string;
  /** Server-classified. */
  event: TaskEvent;
  worker_id: string | null;
  claim_count: number;
  retry_attempt: number;
  /** On "claimed": how long it waited; on leaving a claim: how long it ran. */
  elapsed_ms: number | null;
  /** The attempt's error, on retry_scheduled. */
  detail: string | null;
}

export interface TaskTreeNode {
  task_id: string;
  parent_task_id: string | null;
  queue_status: string;
  task_type: string | null;
  updated_at: string;
}

export interface TaskDetail {
  task: TaskRow;
  /** Oldest first, at most 200. */
  transitions: TaskTransition[];
  /** Every task in the same tree, root first; includes this task. */
  tree: TaskTreeNode[];
}

/** The filters of the all-tasks list; each is sent only when set. */
export interface TasksParams {
  /** Comma list of queue statuses, all live or all finished; omitted = live (queued, claimed). */
  status?: string;
  /** Window of a finished view: `1h`, `24h` (default), `7d`, `30d`. Ignored for live views. */
  since?: "1h" | "24h" | "7d" | "30d";
  kind?: string;
  org?: string;
  worker?: string;
  q?: string;
}

export interface CancelTaskResponse {
  run_id: string;
  /** Nothing was driving the run, so it was ended at once. */
  closed: boolean;
}

/** The scopes staff can pause. */
export type PauseScope = "all" | "source_type" | "workspace";

export interface QueuePause {
  id: string;
  /**
   * `app`: an app environment holding its own queued work, written by the app.
   * `app_function` / `app_function_schedule`: an operator's pause of one app function (or of
   * its cron fires only), set in the app's console and mirrored here.
   * `app_functions_paused`: an operator's pause of a whole app, set in the app's console.
   * `org_functions_paused`: the org's functions kill switch (`pause_app_functions`), one row per
   * app of a stopped org.
   */
  scope:
    | PauseScope
    | "app"
    | "app_function"
    | "app_function_schedule"
    | "app_functions_paused"
    | "org_functions_paused";
  /**
   * "" for all; the kind; the workspace uuid; `<app_id>/<environment>` for an app;
   * `<app_id>/<function>` for a function pause.
   */
  target: string;
  /** Workspace name when scope = workspace; app name for an app hold, a function, app or org
   *  pause. */
  target_label: string | null;
  /** The app's org, for an app or org pause. */
  org_id?: string | null;
  /** The org's name, for an app or org pause. */
  org_label?: string | null;
  reason: string;
  /** Email. */
  paused_by: string;
  paused_at: string;
  /** Null = until resumed. */
  expires_at: string | null;
  /** Runs waiting behind this pause right now. */
  held_runs: number;
}

export interface PausesResponse {
  pauses: QueuePause[];
  /** Apps holding their own queued work: routine, so listed apart from the pauses. */
  app_holds: QueuePause[];
  /** Operators' pauses of one app function, set in the app's console. */
  function_pauses: QueuePause[];
  /** Operators' pauses of a whole app, and the org kill switch's hold of each app. */
  app_pauses?: QueuePause[];
}

/** `POST /org-pauses/{org_id}/discard`. */
export interface DiscardOrgHeldResponse {
  /** The org's apps the switch holds. */
  apps: number;
  /** Queued runs dropped. */
  discarded: number;
}

export interface CreatePauseBody {
  scope: PauseScope;
  target?: string;
  reason: string;
  expires_in_secs?: number;
}

/** One queue lane: a group of run kinds that need the same thing, with its limits and load. */
export interface Lane {
  /** "compile" | "default" | "heavy" | "interactive" | "js" | "pipeline" | "sandbox"; open-ended. */
  lane: string;
  /** Run kinds in the lane; empty for "default" (every kind not listed elsewhere). */
  kinds: string[];
  /** Runs a live worker is driving now, fleet-wide. */
  in_flight: number;
  /** Runs queued that nobody is driving. */
  waiting: number;
  oldest_wait_secs: number;
  /** Fleet-wide limit; null = none; 0 = lane closed. */
  max_in_flight: number | null;
  /** Per-workspace limit; null = none. */
  max_in_flight_per_workspace: number | null;
  /** Empty when never set. */
  reason: string;
  updated_by: string | null;
  updated_at: string | null;
}

export interface LanesResponse {
  lanes: Lane[];
}

export interface SetLaneLimitBody {
  max_in_flight: number | null;
  max_in_flight_per_workspace: number | null;
  reason: string;
}

export interface KindLatency {
  kind: string;
  /** Claimable now. */
  queued: number;
  running: number;
  oldest_queued_secs: number | null;
  /** Claims in the window. */
  started: number;
  wait_p50_ms: number | null;
  wait_p95_ms: number | null;
  /** Claims that ended in the window, any outcome. */
  finished: number;
  /** Of those, failed or dead-lettered. */
  failed: number;
  run_p50_ms: number | null;
  run_p95_ms: number | null;
}

export interface LatencyResponse {
  hours: number;
  oldest_queued_secs: number | null;
  wait_p95_ms: number | null;
  kinds: KindLatency[];
  /** The kinds a pause can hold: root-run source types with live work. */
  pause_kinds: string[];
}

export interface RunReaperResponse {
  rows_affected: number;
}

const BASE = "/admin/internal-jobs";

/** The all-tasks list path, paged on the console's one contract (`services/api/adminList.ts`). */
export const INTERNAL_JOBS_PATHS = {
  tasks: `${BASE}/tasks`
} as const;

export const InternalJobsService = {
  async queueStats(): Promise<QueueStatsResponse> {
    const response = await apiClient.get<QueueStatsResponse>(`${BASE}/queue-stats`);
    return response.data;
  },

  async failureGroups(days: number): Promise<FailureGroupsResponse> {
    const response = await apiClient.get<FailureGroupsResponse>(`${BASE}/failure-groups`, {
      params: { days }
    });
    return response.data;
  },
  async recentFailures(limit: number = 50): Promise<QueueRow[]> {
    const response = await apiClient.get<QueueRow[]>(`${BASE}/recent-failures`, {
      params: { limit }
    });
    return response.data;
  },

  async reenqueueDead(taskId: string): Promise<QueueRow> {
    const response = await apiClient.post<QueueRow>(
      `${BASE}/dead-letter/${encodeURIComponent(taskId)}/reenqueue`
    );
    return response.data;
  },

  async deleteDead(taskId: string): Promise<void> {
    await apiClient.delete(`${BASE}/dead-letter/${encodeURIComponent(taskId)}`);
  },

  async taskDetail(taskId: string): Promise<TaskDetail> {
    const response = await apiClient.get<TaskDetail>(`${BASE}/tasks/${encodeURIComponent(taskId)}`);
    return response.data;
  },

  /** Asks the task's run to stop. 409 `{error: "not_live"}` when the task already ended. */
  async cancelTask(taskId: string): Promise<CancelTaskResponse> {
    const response = await apiClient.post<CancelTaskResponse>(
      `${BASE}/tasks/${encodeURIComponent(taskId)}/cancel`
    );
    return response.data;
  },

  /** Platform-wide staff only: a bounded grant gets 404. */
  async pauses(): Promise<PausesResponse> {
    const response = await apiClient.get<PausesResponse>(`${BASE}/pauses`);
    return response.data;
  },

  async createPause(body: CreatePauseBody): Promise<QueuePause> {
    const response = await apiClient.post<QueuePause>(`${BASE}/pauses`, body);
    return response.data;
  },

  async deletePause(id: string): Promise<void> {
    await apiClient.delete(`${BASE}/pauses/${encodeURIComponent(id)}`);
  },

  /** Drop the queued runs an org's functions kill switch holds, while it holds them. */
  async discardOrgHeld(orgId: string): Promise<DiscardOrgHeldResponse> {
    const response = await apiClient.post<DiscardOrgHeldResponse>(
      `${BASE}/org-pauses/${encodeURIComponent(orgId)}/discard`
    );
    return response.data;
  },

  async lanes(): Promise<LanesResponse> {
    const response = await apiClient.get<LanesResponse>(`${BASE}/lanes`);
    return response.data;
  },

  async setLaneLimit(lane: string, body: SetLaneLimitBody): Promise<Lane> {
    const response = await apiClient.put<Lane>(`${BASE}/lanes/${encodeURIComponent(lane)}`, body);
    return response.data;
  },

  async latency(hours: number): Promise<LatencyResponse> {
    const response = await apiClient.get<LatencyResponse>(`${BASE}/latency`, {
      params: { hours }
    });
    return response.data;
  },

  async workers(): Promise<WorkersResponse> {
    const response = await apiClient.get<WorkersResponse>(`${BASE}/workers`);
    return response.data;
  },

  async scheduled(): Promise<ScheduledJob[]> {
    const response = await apiClient.get<ScheduledJob[]>(`${BASE}/scheduled`);
    return response.data;
  },

  async runReaper(): Promise<RunReaperResponse> {
    const response = await apiClient.post<RunReaperResponse>(`${BASE}/run-reaper`);
    return response.data;
  },

  /**
   * Trigger any scheduled job by its registry `trigger_path`. The backend
   * returns the full path including the `/api` prefix; the axios client already
   * has `/api` in its baseURL, so strip it before posting.
   */
  async runScheduled(
    triggerPath: string
  ): Promise<{ rows_affected?: number; rows_deleted?: number }> {
    const path = triggerPath.replace(/^\/api(?=\/)/, "");
    const response = await apiClient.post<{ rows_affected?: number; rows_deleted?: number }>(path);
    return response.data;
  }
};
