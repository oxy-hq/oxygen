import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "sonner";
import queryKeys from "@/hooks/api/queryKey";
import useCurrentProjectBranch from "@/hooks/useCurrentProjectBranch";
import { DecisionService } from "@/services/api/decisions";
import type { DecisionRunStatus, DecisionRunsFilter } from "@/types/decision";

const LIVE_REFETCH_MS = 3_000;
const IDLE_REFETCH_MS = 30_000;

const isLive = (status: DecisionRunStatus | undefined) =>
  status === "queued" || status === "running";

/** The project id only, never the branch (see `DecisionService`). */
function useProjectId() {
  const { project } = useCurrentProjectBranch();
  return project?.id ?? "";
}

/** The workspace's runs. Polls quickly while any listed run is in flight. */
export function useDecisionRuns(filter: DecisionRunsFilter) {
  const projectId = useProjectId();
  return useQuery({
    queryKey: queryKeys.decision.runs(projectId, filter),
    queryFn: () => DecisionService.listRuns(projectId, filter),
    enabled: Boolean(projectId),
    refetchInterval: (query) =>
      query.state.data?.runs.some((r) => isLive(r.status)) ? LIVE_REFETCH_MS : IDLE_REFETCH_MS,
    retry: false
  });
}

/** One run: polled while it is queued or running, then left alone. */
export function useDecisionRun(runId: string) {
  const projectId = useProjectId();
  return useQuery({
    queryKey: queryKeys.decision.run(projectId, runId),
    queryFn: () => DecisionService.getRun(projectId, runId),
    enabled: Boolean(projectId && runId),
    refetchInterval: (query) => (isLive(query.state.data?.run.status) ? LIVE_REFETCH_MS : false),
    retry: false
  });
}

/** Per-entity detail of one candidate; asked for only when the run kept some. */
export function useDecisionDetail(runId: string, candidate: number, enabled: boolean) {
  const projectId = useProjectId();
  return useQuery({
    queryKey: queryKeys.decision.detail(projectId, runId, candidate),
    queryFn: () => DecisionService.getDetail(projectId, runId, { candidate, limit: 2000 }),
    enabled: Boolean(projectId && runId) && enabled,
    retry: false
  });
}

/** How an optimize reached its pick; asked for once the run's results are stored. */
export function useDecisionSearch(runId: string, enabled: boolean) {
  const projectId = useProjectId();
  return useQuery({
    queryKey: queryKeys.decision.search(projectId, runId),
    queryFn: () => DecisionService.getSearch(projectId, runId),
    enabled: Boolean(projectId && runId) && enabled,
    // A stored run's search never changes, and each read replays every saved score.
    staleTime: Number.POSITIVE_INFINITY,
    retry: false
  });
}

/** Cancel a queued or running run; a run that closed first answers 409, shown as a toast. */
export function useCancelDecisionRun() {
  const projectId = useProjectId();
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (runId: string) => DecisionService.cancelRun(projectId, runId),
    onSuccess: () => toast.success("Run cancelled"),
    onError: (error) => toast.error(error.message),
    onSettled: () => queryClient.invalidateQueries({ queryKey: queryKeys.decision.all })
  });
}
