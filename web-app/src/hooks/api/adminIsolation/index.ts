import { useQuery } from "@tanstack/react-query";
import {
  ISOLATION_PATHS,
  type IsolationRun,
  type IsolationRunsParams,
  IsolationService
} from "@/services/api/adminIsolation";
import { useAdminList } from "../adminList/useAdminList";
import queryKeys from "../queryKey";

/** The isolated runs, newest first, a page at a time through the server's `Link`. */
export const useIsolationRuns = (params: IsolationRunsParams) =>
  useAdminList<IsolationRun>({
    queryKey: queryKeys.adminIsolation.runs(),
    path: ISOLATION_PATHS.runs,
    params: { kind: params.kind, status: params.status }
  });

/** The last `days` of isolated runs, counted. */
export const useIsolationSummary = (days: number) =>
  useQuery({
    queryKey: queryKeys.adminIsolation.summary(days),
    queryFn: () => IsolationService.summary(days)
  });
