import { type QueryClient, useQuery } from "@tanstack/react-query";
import { AccessControlService } from "@/services/api/accessControl";
import type { AccessCatalog } from "@/types/accessControl";
import { accessKeys } from "./accessKeys";

/**
 * The roles, capabilities and actions, read from the server's own model so the console
 * keeps no copy of them. The catalog changes only with a deploy, hence the long stale time.
 */
export const useAccessCatalog = (enabled = true) =>
  useQuery({
    queryKey: accessKeys.catalog,
    queryFn: AccessControlService.catalog,
    enabled,
    staleTime: 10 * 60_000
  });

/** A role's label from a catalog; the id itself while the catalog is not there. */
export const roleLabelIn = (catalog: AccessCatalog | undefined, id: string): string =>
  catalog?.roles?.find((r) => r.id === id)?.label ?? id;

/** A role's one-line summary from a catalog; empty until it loads. */
export const roleSummaryIn = (catalog: AccessCatalog | undefined, id: string): string =>
  catalog?.roles?.find((r) => r.id === id)?.summary ?? "";

/** `roleLabelIn` bound to the catalog this component sees. */
export const useRoleLabel = (enabled = true): ((id: string) => string) => {
  const { data } = useAccessCatalog(enabled);
  return (id) => roleLabelIn(data, id);
};

/** For a callback with no hook (a mutation's toast): whatever the cache already holds. */
export const roleLabelFromCache = (qc: QueryClient, id: string): string =>
  roleLabelIn(qc.getQueryData<AccessCatalog>(accessKeys.catalog), id);

/** A role's label and summary, read from the catalog for the pages that show a role. */
export const useRoleCopy = (enabled = true) => {
  const { data } = useAccessCatalog(enabled);
  return {
    label: (id: string) => roleLabelIn(data, id),
    summary: (id: string) => roleSummaryIn(data, id)
  };
};
