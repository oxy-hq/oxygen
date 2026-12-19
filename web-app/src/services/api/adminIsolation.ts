import { apiClient } from "./axios";

/** The isolated run kinds `/admin/isolation/runs` reads (the server refuses others). */
export type IsolationKind = "isolation_agent" | "isolation_probe";

/**
 * One isolated run, with what its executor reported. A run still queued or running has
 * no report: its report fields are null, which is "not measured", never 0.
 */
export interface IsolationRun {
  id: string;
  kind: IsolationKind;
  status: string;
  error_message: string | null;
  created_at: string;
  updated_at: string;
  workspace_id: string;
  workspace_name: string | null;
  org_id: string | null;
  org_name: string | null;
  org_slug: string | null;
  backend: string | null;
  env_id: string | null;
  acquire_ms: number | null;
  release_ms: number | null;
  release_error: string | null;
  exit_kind: string | null;
  exit_code: number | null;
  model_calls: number | null;
  failed_model_calls: number | null;
  input_tokens: number | null;
  output_tokens: number | null;
}

/** A window's numbers. `acquire_*_ms` are null when no run in it reported an acquire. */
export interface IsolationSummary {
  days: number;
  runs: number;
  done: number;
  failed: number;
  in_flight: number;
  acquire_p50_ms: number | null;
  acquire_p95_ms: number | null;
  model_calls: number;
  failed_model_calls: number;
  input_tokens: number;
  output_tokens: number;
}

export interface IsolationRunsParams {
  kind?: IsolationKind;
  status?: string;
}

/** The list path, paged on the console's one contract (`services/api/adminList.ts`). */
export const ISOLATION_PATHS = {
  runs: "/admin/isolation/runs",
  summary: "/admin/isolation/summary"
} as const;

export const IsolationService = {
  async summary(days: number): Promise<IsolationSummary> {
    const res = await apiClient.get<IsolationSummary>(ISOLATION_PATHS.summary, {
      params: { days }
    });
    return res.data;
  }
};
