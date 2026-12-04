import { type AdminListPage, fetchAdminPage } from "./adminList";
import { apiClient } from "./axios";

/**
 * One row in the recent-compiles list. Mirrors the backend's
 * `admin::compiles::CompileRow`.
 */
export interface CompileRow {
  revision_id: string;
  workspace_id: string;
  git_sha: string;
  branch: string | null;
  status: "compiling" | "ready" | "failed" | string;
  kind: "main" | "draft" | string;
  owner_user_id: string | null;
  compiler_version: string;
  schema_version: number;
  started_at: string;
  finished_at: string | null;
  duration_ms: number | null;
  file_count_seen: number;
  file_count_compiled: number;
  file_count_failed: number;
  is_current_for_workspace: boolean;
}

export interface CompileFailure {
  path: string;
  kind: "yaml" | "io" | "shape" | "duplicate" | string;
  message: string;
}

/** One entity successfully compiled into a revision — the "which compiled" unit. */
export interface CompiledEntity {
  kind: string;
  name: string;
  file_path: string;
}

export interface CompileDetail extends CompileRow {
  /**
   * `failures` kept the revision from promoting; `problems` did not (a decision or its
   * paired control file that did not compile is reported per file, never fatal).
   */
  error_summary: {
    failures?: CompileFailure[];
    problems?: CompileFailure[];
    fatal?: string;
  } | null;
  /** Every entity successfully compiled into this revision ("which compiled"). */
  compiled_entities: CompiledEntity[];
}

/**
 * One page of compile history, newest first, on the console's one list contract
 * (`services/api/adminList.ts`): `next` is the server's `rel="next"` when older
 * revisions exist. The history counts nothing, so `total` is always `null`.
 */
export type ListCompilesResponse = AdminListPage<CompileRow>;

/**
 * One aggregated row in the "By workspace" view. Mirrors the backend's
 * `admin::compiles::WorkspaceCompileRow`: a rollup of a workspace's
 * compile history (current vs. latest revision, ready/failed counts)
 * so operators can scan tenants without expanding every revision list.
 */
export interface WorkspaceCompileRow {
  workspace_id: string;
  workspace_name: string | null;
  /** The workspace's org — several workspaces share a name across orgs. */
  org_name: string | null;
  workspace_path: string | null;
  current_revision_id: string | null;
  current_status: string | null;
  current_git_sha: string | null;
  latest_revision_id: string | null;
  latest_status: string | null;
  latest_started_at: string | null;
  last_ready_at: string | null;
  revision_count: number;
  ready_count: number;
  failed_count: number;
  current_is_latest_ready: boolean;
  /**
   * When the newest finished main compile *task* failed and nothing compiled since. A
   * compile refused before it writes a revision leaves `latest_status` untouched, so
   * this is the only trace of it. Absent from servers that predate the field.
   */
  latest_attempt_failed_at?: string | null;
  /** That attempt's error, as its run recorded it. */
  latest_attempt_error?: string | null;
}

export interface ListWorkspaceCompilesResponse {
  rows: WorkspaceCompileRow[];
  total_returned: number;
}

interface BatchRunResult {
  workspace_id: string;
  task_id: string | null;
  error: string | null;
}

export interface BatchRunResponse {
  enqueued: number;
  results: BatchRunResult[];
}

interface BatchPromoteResult {
  revision_id: string;
  workspace_id: string | null;
  error: string | null;
}

export interface BatchPromoteResponse {
  promoted: number;
  results: BatchPromoteResult[];
}

export interface RunCompileRequest {
  workspace_id: string;
  git_sha?: string;
  branch?: string;
  promote?: boolean;
}

export interface RunCompileResponse {
  task_id: string;
  workspace_id: string;
  promote: boolean;
}

export interface BackfillResponse {
  enqueued: number;
  /** True when the batch cap was hit and more uncompiled workspaces remain. */
  remaining: boolean;
  task_ids: string[];
}

export interface PromoteResponse {
  revision_id: string;
  workspace_id: string;
}

const BASE = "/admin/compiles";

export const CompilesService = {
  /** The newest page of history. A polled view reads only this one. */
  list(params: {
    limit?: number;
    workspace_id?: string;
    org_id?: string;
    status?: string;
  }): Promise<ListCompilesResponse> {
    return fetchAdminPage<CompileRow>({ path: BASE, params });
  },

  /** Aggregated "By workspace" rollup — one row per workspace. */
  async listWorkspaces(params: {
    limit?: number;
    offset?: number;
    q?: string;
    status?: string;
  }): Promise<ListWorkspaceCompilesResponse> {
    const res = await apiClient.get<ListWorkspaceCompilesResponse>(`${BASE}/workspaces`, {
      params
    });
    return res.data;
  },

  /** Enqueue a promoting compile for each selected workspace. */
  async batchRun(workspaceIds: string[], promote: boolean): Promise<BatchRunResponse> {
    const res = await apiClient.post<BatchRunResponse>(`${BASE}/batch/run`, {
      workspace_ids: workspaceIds,
      promote
    });
    return res.data;
  },

  /** Repoint each selected revision's workspace at that revision. */
  async batchPromote(revisionIds: string[]): Promise<BatchPromoteResponse> {
    const res = await apiClient.post<BatchPromoteResponse>(`${BASE}/batch/promote`, {
      revision_ids: revisionIds
    });
    return res.data;
  },

  async detail(revisionId: string): Promise<CompileDetail> {
    const res = await apiClient.get<CompileDetail>(`${BASE}/${encodeURIComponent(revisionId)}`);
    return res.data;
  },

  async runNow(request: RunCompileRequest): Promise<RunCompileResponse> {
    const res = await apiClient.post<RunCompileResponse>(`${BASE}/run`, request);
    return res.data;
  },

  /** Enqueue a promoting compile for every workspace that has never been compiled. */
  async backfillUncompiled(): Promise<BackfillResponse> {
    const res = await apiClient.post<BackfillResponse>(`${BASE}/backfill`);
    return res.data;
  },

  /**
   * Rollback lever: repoint the revision's workspace at this (ready, main)
   * revision — used to revert a bad compile to a known-good prior one.
   */
  async promote(revisionId: string): Promise<PromoteResponse> {
    const res = await apiClient.post<PromoteResponse>(
      `${BASE}/${encodeURIComponent(revisionId)}/promote`
    );
    return res.data;
  }
};
