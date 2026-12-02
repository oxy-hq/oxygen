import { AxiosError } from "axios";
import type {
  DecisionDetailView,
  DecisionRunList,
  DecisionRunsFilter,
  DecisionRunView,
  DecisionSearchView
} from "@/types/decision";
import { apiClient } from "./axios";

/** The gate's envelope (`{ message, code }`), or axios' own error. */
function rethrow(error: unknown): never {
  if (error instanceof AxiosError) {
    const data = error.response?.data as { message?: unknown } | undefined;
    if (typeof data?.message === "string" && data.message) throw new Error(data.message);
  }
  throw error;
}

/**
 * No `branch` anywhere: the decision routes read persisted runs and answer from
 * any replica, like the experiments client.
 */
const runsPath = (projectId: string) => `/projects/${projectId}/decisions/runs`;
const runPath = (projectId: string, runId: string) =>
  `${runsPath(projectId)}/${encodeURIComponent(runId)}`;

/** Client for the decision-run routes. */
export class DecisionService {
  static async listRuns(projectId: string, filter: DecisionRunsFilter): Promise<DecisionRunList> {
    try {
      const response = await apiClient.get<DecisionRunList>(runsPath(projectId), {
        params: filter
      });
      return response.data;
    } catch (error) {
      rethrow(error);
    }
  }

  static async getRun(projectId: string, runId: string): Promise<DecisionRunView> {
    try {
      const response = await apiClient.get<DecisionRunView>(runPath(projectId, runId));
      return response.data;
    } catch (error) {
      rethrow(error);
    }
  }

  static async cancelRun(projectId: string, runId: string): Promise<void> {
    try {
      await apiClient.post(`${runPath(projectId, runId)}/cancel`);
    } catch (error) {
      rethrow(error);
    }
  }

  static async getSearch(projectId: string, runId: string): Promise<DecisionSearchView> {
    try {
      const response = await apiClient.get<DecisionSearchView>(
        `${runPath(projectId, runId)}/search`
      );
      return response.data;
    } catch (error) {
      rethrow(error);
    }
  }

  static async getDetail(
    projectId: string,
    runId: string,
    query: { candidate?: number; limit?: number }
  ): Promise<DecisionDetailView> {
    try {
      const response = await apiClient.get<DecisionDetailView>(
        `${runPath(projectId, runId)}/detail`,
        { params: query }
      );
      return response.data;
    } catch (error) {
      rethrow(error);
    }
  }
}
