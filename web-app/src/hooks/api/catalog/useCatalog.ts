import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { CatalogService } from "@/services/api/catalog";
import { AdminOltpService } from "@/services/api/oltp";
import queryKeys from "../queryKey";

/** Every built-in app, its installs and their stores. */
export const useCatalog = () =>
  useQuery({ queryKey: queryKeys.catalog.list(), queryFn: CatalogService.list });

/**
 * The Catalog page's writes. Each re-reads the list when it settles. `provision`
 * is the operator's act (`POST /admin/orgs/{org}/oltp/provision` with the app's writer),
 * then a refresh, so the install's tables are there at once.
 */
export const useCatalogActions = () => {
  const qc = useQueryClient();
  const settled = () => qc.invalidateQueries({ queryKey: queryKeys.catalog.all });
  return {
    setDefault: useMutation({
      mutationFn: ({ appId, on }: { appId: string; on: boolean }) =>
        CatalogService.setDefault(appId, on),
      onSettled: settled
    }),
    install: useMutation({
      mutationFn: ({ appId, orgId }: { appId: string; orgId: string }) =>
        CatalogService.install(appId, orgId),
      onSettled: settled
    }),
    refresh: useMutation({
      mutationFn: ({ appId, installId }: { appId: string; installId: string }) =>
        CatalogService.refresh(appId, installId),
      onSettled: settled
    }),
    provision: useMutation({
      mutationFn: async (v: {
        appId: string;
        installId: string;
        orgId: string;
        writer: string;
      }) => {
        await AdminOltpService.provision(v.orgId, [v.writer]);
        return CatalogService.refresh(v.appId, v.installId);
      },
      onSettled: settled
    }),
    retire: useMutation({
      mutationFn: (appId: string) => CatalogService.retire(appId),
      onSettled: settled
    })
  };
};
