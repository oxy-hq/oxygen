import type {
  AppPauseBody,
  FunctionFailureQuery,
  FunctionFailureSummary,
  FunctionPauseBody,
  FunctionsAccess
} from "@/types/appPauses";
import { apiClient } from "./axios";

const appPath = (id: string) => `/customer-apps/${encodeURIComponent(id)}`;

/**
 * The operator control plane over an app's functions: who is paused, and the fleet's
 * failing functions. Beside `customApps.ts` rather than in it, as `appBuildChecks.ts` is.
 */
export const CustomAppPausesService = {
  /** The app's pause and every per-function pause that still holds. */
  async getFunctionsAccess(id: string): Promise<FunctionsAccess> {
    const response = await apiClient.get(`${appPath(id)}/functions-access`);
    return response.data;
  },

  /** Pause or resume every function of the app. Returns the new state. */
  async setFunctionsAccess(id: string, body: AppPauseBody): Promise<FunctionsAccess> {
    const response = await apiClient.put(`${appPath(id)}/functions-access`, body);
    return response.data;
  },

  /** Pause or resume one function, or only its schedule. Returns the new state. */
  async setFunctionAccess(
    id: string,
    name: string,
    body: FunctionPauseBody
  ): Promise<FunctionsAccess> {
    const response = await apiClient.put(
      `${appPath(id)}/functions-access/${encodeURIComponent(name)}`,
      body
    );
    return response.data;
  },

  /** Production's failing functions, grouped by app and function, worst first. */
  async functionFailures(query: FunctionFailureQuery): Promise<FunctionFailureSummary> {
    const response = await apiClient.get("/customer-apps/function-failures/summary", {
      params: { since: query.since, until: query.until, org_id: query.orgId }
    });
    return response.data;
  }
};
