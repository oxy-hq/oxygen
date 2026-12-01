import { useQuery } from "@tanstack/react-query";
import { WorkspaceService, type WorkspaceSummary } from "@/services/api/workspaces";
import useCurrentOrg from "@/stores/useCurrentOrg";
import type { Workspace } from "@/types/workspace";
import queryKeys from "../queryKey";
import { deriveMaterializingState, shouldRetryWorkspaceQuery } from "./materializing";

export const useWorkspace = (workspaceId: string) => {
  const query = useQuery<Workspace>({
    queryKey: queryKeys.workspaces.item(workspaceId),
    queryFn: () => WorkspaceService.getWorkspace(workspaceId),
    // The working copy isn't on disk YET (pod restart / rolling update). That's
    // a readiness state, not a failure — keep retrying instead of surfacing it,
    // or the shell toasts and redirects on a condition that fixes itself.
    retry: shouldRetryWorkspaceQuery,
    retryDelay: 5_000
  });

  return { ...query, ...deriveMaterializingState(query) };
};

export const useAllWorkspaces = (orgIdOverride?: string) => {
  const storeOrgId = useCurrentOrg((s) => s.org?.id);
  const orgId = orgIdOverride ?? storeOrgId;

  return useQuery<WorkspaceSummary[]>({
    queryKey: queryKeys.workspaces.listByOrg(orgId),
    queryFn: () => {
      if (!orgId) return Promise.resolve([]);
      return WorkspaceService.listAllWorkspaces(orgId);
    },
    enabled: !!orgId,
    // Poll every 3 s while any workspace is still cloning so the UI updates
    // automatically once the background git clone finishes.
    refetchInterval: (query) => {
      const data = query.state.data;
      return data?.some((p) => p.status === "cloning") ? 3000 : false;
    }
  });
};
