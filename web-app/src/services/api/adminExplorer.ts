export interface ExplorerThread {
  id: string;
  title: string;
  input_snippet: string;
  source_type: string;
  is_processing: boolean;
  created_at: string;
  user_email: string | null;
  workspace_id: string | null;
  workspace_name: string | null;
  org_id: string | null;
  org_name: string | null;
  org_slug: string | null;
}

export interface ExplorerRun {
  id: string;
  question_snippet: string;
  task_status: string | null;
  source_type: string | null;
  error_message: string | null;
  created_at: string;
  thread_id: string | null;
  workspace_id: string | null;
  workspace_name: string | null;
  org_id: string | null;
  org_name: string | null;
  org_slug: string | null;
  user_email: string | null;
}

export interface ExplorerQueryParams {
  search?: string;
  /** Resource-specific: run `task_status`, or "live"/"done" for threads. */
  status?: string;
  sourceType?: string;
  /** Scope results to one tenant's workspaces. Omit for the cross-tenant view. */
  orgId?: string;
  /** Rows per page; the server clamps it to 1–100. */
  pageSize?: number;
}

/** The list paths, paged on the console's one contract (`services/api/adminList.ts`). */
export const EXPLORER_PATHS = {
  threads: "/admin/explorer/threads",
  runs: "/admin/explorer/runs"
} as const;

/** The first page's query string. Later pages come from the server's `Link`. */
export function explorerWireParams(params: ExplorerQueryParams) {
  return {
    search: params.search || undefined,
    status: params.status,
    source_type: params.sourceType,
    org_id: params.orgId,
    page_size: params.pageSize
  };
}
